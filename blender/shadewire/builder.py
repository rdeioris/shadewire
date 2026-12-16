# SPDX-FileCopyrightText: 2026 Roberto De Ioris
# SPDX-License-Identifier: GPL-3.0-or-later

"""Builds a Blender material node tree from a Shadewire IR document (`shadewire ir --json`).

Values are lists of components; a component is a Python float (a constant, folded on the spot) or a node
output socket. Ops work component by component with Math nodes (vector ops use Vector Math), so every
Shadewire op has an exact node form except the noises, which use Blender's own noise textures.

A named model (standard_surface, open_pbr_surface, gltf_pbr) becomes one Principled BSDF, its inputs driven by
the model's fields. A closure tree (the `surface` model) becomes shader nodes, one BSDF per lobe: each lobe's weight (the product of the mixes, multiplies and layers
above it) goes into the lobe's color when the lobe scales by one, else through a Mix Shader with black. A
`layer` passes its base what the top does not reflect (one minus the top's albedo), as MaterialX's own
GLSL does; the lobes are summed with Add Shader.

Every IR name is looked up in a table of handlers, one table per kind of name: `NODE_KINDS` (DAG node kinds),
`CONTEXT_READS`, `OPS`, `LOBES`, `CLOSURE_OPS` (layer, mix, add, multiply over BSDFs, and the empty closure),
`EMISSION_OPS` (the same over EDFs), `EMITTERS` and `MODELS`. A name a table lacks is warned about and reads as zero.
"""

import math
import os

import bpy

WIDTH = {"float": 1, "integer": 1, "boolean": 1, "vector2": 2, "vector3": 3, "color3": 3, "vector4": 4, "color4": 4}
COLUMN = 220
ROW = 160
SPACES = {"model": "OBJECT", "object": "OBJECT", "world": "WORLD"}
BLACK = [0.0, 0.0, 0.0]
WHITE = [1.0, 1.0, 1.0]


class Lobe:
    """A lobe's inputs as the handlers read them: `get` reads an input (or its fallback) at a width, `w` is
    the weight (three components) with the lobe's own `weight` input folded in."""

    def __init__(self, builder, node, weight):
        self.builder = builder
        self.node = node
        self.inputs = node["inputs"]
        self.settings = node.get("settings", {})
        self.normal = builder.vector(self.get("normal", 3, BLACK)) if "normal" in self.inputs else None
        self.tangent = builder.vector(self.get("tangent", 3, BLACK)) if "tangent" in self.inputs else None
        own = self.get("weight", 1, [1.0])[0]
        self.w = [builder.mul(c, own) for c in weight]

    def get(self, key, width, fallback):
        if key not in self.inputs:
            return self.builder.widen(fallback, width)
        return self.builder.field(self.inputs[key], width)

    def tinted(self, color):
        """`color` times the weight: the weight of a lobe whose response scales by its color."""
        return [self.builder.mul(c, x) for c, x in zip(self.builder.widen(color, 3), self.w)]

    def roughness(self, key="roughness"):
        """MaterialX's GGX alpha (vector2) as Blender's roughness, its square root."""
        b = self.builder
        alpha = self.get(key, 2, [0.0])
        return b.math("SQRT", b.math("MAXIMUM", b.mul(b.add(alpha[0], alpha[1]), 0.5), 0.0))

    def shader(self, kind, inputs, **props):
        """A shader node with the lobe's normal and tangent linked; its output."""
        b = self.builder
        n = b.node(kind, inputs, **props)
        n.hide = False
        if self.normal is not None and "Normal" in n.inputs:
            b.set_input(n.inputs["Normal"], self.normal)
        if self.tangent is not None and "Tangent" in n.inputs:
            b.set_input(n.inputs["Tangent"], self.tangent)
        return n.outputs[0]

    def scaled(self, shader):
        """`shader` under the weight's luminance, for lobes without a color to tint."""
        b = self.builder
        if self.w == WHITE:
            return shader
        return b.scaled(shader, b.math("MINIMUM", b.luminance(self.w), 1.0))


class Builder:
    def __init__(self, material, doc, base_dir, resolve=None):
        self.material = material
        self.doc = doc
        self.resolve = resolve or (lambda file: os.path.join(base_dir, file))
        material.use_nodes = True
        self.tree = material.node_tree
        self.tree.nodes.clear()
        self.warnings = []
        self.values = []
        self.split_cache = {}
        self.single = {}
        self.depth = {}
        self.column_rows = {}
        self.black = None
        self.integers = integer_math(self.tree)

    # ------------------------------------------------------------------ nodes and layout

    def warn(self, message):
        if message not in self.warnings:
            self.warnings.append(message)

    def node(self, kind, inputs=(), **props):
        """A new node; `inputs` are (socket key, component) pairs; its column follows its deepest input."""
        n = self.tree.nodes.new(kind)
        for key, value in props.items():
            setattr(n, key, value)
        depth = 0
        for key, value in inputs:
            depth = max(depth, self.set_input(n.inputs[key], value))
        self.place(n, depth + 1)
        return n

    def place(self, n, depth):
        self.depth[n.name] = depth
        row = self.column_rows.get(depth, 0)
        self.column_rows[depth] = row + 1
        n.location = (depth * COLUMN, -row * ROW)
        n.hide = n.bl_idname in ("ShaderNodeMath", "ShaderNodeSeparateXYZ", "ShaderNodeCombineXYZ")

    def set_input(self, socket, value):
        """Links a socket or sets a constant (float, or a 3/4 list for vector and color sockets); its depth."""
        if isinstance(value, (int, float)):
            if socket.type in ("VECTOR", "RGBA"):
                n = len(socket.default_value)
                socket.default_value = [float(value)] * n if n != 4 else [float(value)] * 3 + [1.0]
            else:
                socket.default_value = float(value)
            return 0
        if isinstance(value, (list, tuple)):
            n = len(socket.default_value)
            socket.default_value = list(value)[:n] + [1.0] * max(0, n - len(value))
            return 0
        self.tree.links.new(value, socket)
        return self.depth.get(value.node.name, 0)

    def single_node(self, key, kind, **props):
        """One shared node per key (the Geometry node, the UV map...)."""
        if key not in self.single:
            n = self.node(kind, **props)
            n.hide = False
            self.single[key] = n
        return self.single[key]

    # ------------------------------------------------------------------ component math

    def math(self, op, *args, **props):
        if all(isinstance(a, (int, float)) for a in args):
            folded = fold(op, [float(a) for a in args])
            if folded is not None:
                return folded
        return self.node("ShaderNodeMath", list(enumerate(args)), operation=op, **props).outputs[0]

    def add(self, a, b):
        if b == 0.0:
            return a
        if a == 0.0:
            return b
        return self.math("ADD", a, b)

    def sub(self, a, b):
        return a if b == 0.0 else self.math("SUBTRACT", a, b)

    def mul(self, a, b):
        if a == 1.0:
            return b
        if b == 1.0:
            return a
        if a == 0.0 or b == 0.0:
            return 0.0
        return self.math("MULTIPLY", a, b)

    def lerp(self, bg, fg, t):
        """bg + (fg - bg) * t."""
        if t == 0.0:
            return bg
        if t == 1.0:
            return fg
        if bg == 0.0:
            return self.mul(fg, t)
        return self.math("MULTIPLY_ADD", self.sub(fg, bg), t, bg)

    def luminance(self, comps):
        comps = self.widen(comps, 3)
        return self.add(self.add(self.mul(comps[0], 0.2126), self.mul(comps[1], 0.7152)), self.mul(comps[2], 0.0722))

    def split(self, socket, width=3):
        """The components of a vector or color socket."""
        key = (socket.node.name, socket.identifier)
        if key not in self.split_cache:
            n = self.node("ShaderNodeSeparateXYZ", [("Vector", socket)])
            self.split_cache[key] = list(n.outputs[:3])
        return self.split_cache[key][:width]

    def vector(self, comps):
        """A vector socket (or a constant list) holding up to three components."""
        comps = list(comps) + [0.0] * (3 - len(comps))
        if all(isinstance(c, (int, float)) for c in comps[:3]):
            return [float(c) for c in comps[:3]]
        return self.node("ShaderNodeCombineXYZ", list(enumerate(comps[:3]))).outputs[0]

    def vmath(self, op, *vectors):
        """Vector Math over three-component values; returns the node."""
        return self.node("ShaderNodeVectorMath", [(k, self.vector(v)) for k, v in enumerate(vectors)], operation=op)

    def transform(self, vector_socket, kind, src="WORLD", dst="OBJECT"):
        n = self.node("ShaderNodeVectorTransform", [("Vector", vector_socket)], vector_type=kind,
                      convert_from=src, convert_to=dst)
        return n.outputs[0]

    def map_range(self, a, lo, hi, out_lo, out_hi, mode):
        n = self.node("ShaderNodeMapRange", [(0, a), (1, lo), (2, hi), (3, out_lo), (4, out_hi)],
                      interpolation_type=mode, clamp=(mode == "SMOOTHSTEP"))
        return n.outputs[0]

    def equal(self, a, b):
        n = max(len(a), len(b))
        result = 1.0
        for x, y in zip(self.widen(a, n), self.widen(b, n)):
            result = self.mul(result, self.math("COMPARE", x, y, 0.0))
        return result

    # ------------------------------------------------------------------ values

    def widen(self, comps, width):
        """A scalar broadcast to `width` components; longer values truncate, shorter ones pad with 1."""
        if len(comps) == 1 and width > 1:
            return comps * width
        return comps[:width] if len(comps) >= width else comps + [1.0] * (width - len(comps))

    def each(self, width, fn, *vals):
        """`fn` over the components of `vals` (scalars broadcast)."""
        vals = [self.widen(v, width) for v in vals]
        return [fn(*[v[k] for v in vals]) for k in range(width)]

    def field(self, name, width=None):
        for f in self.doc["fields"]:
            if f["name"] == name:
                vals = self.values[f["node"]]
                return self.widen(vals, width) if width else vals
        return None

    def build_values(self):
        for node in self.doc["nodes"]:
            width = WIDTH.get(node["type"], 1)
            handler = NODE_KINDS.get(node["kind"])
            if handler is None:
                self.warn(f"node kind {node['kind']} is not supported; it reads as zero")
                self.values.append([0.0] * width)
                continue
            self.values.append(handler(self, node, width))

    # ------------------------------------------------------------------ DAG node kinds

    def const_node(self, node, width):
        return self.widen(constant(node), width)

    def uniform_node(self, node, width):
        """An editable value: a Value node per scalar, an RGB node for colors."""
        vals = constant(node)
        label = node.get("name", "")
        if node["type"] in ("color3", "color4"):
            n = self.node("ShaderNodeRGB")
            n.outputs[0].default_value = vals[:3] + [1.0]
            n.label = label
            n.hide = False
            return self.split(n.outputs[0]) + vals[3:4]
        comps = []
        for k, x in enumerate(vals):
            n = self.node("ShaderNodeValue")
            n.outputs[0].default_value = x
            n.label = label if len(vals) == 1 else f"{label}[{k}]"
            n.hide = False
            comps.append(n.outputs[0])
        return comps

    def context_node(self, node, width):
        handler = CONTEXT_READS.get(node["read"])
        if handler is None:
            self.warn(f"context read {node['read']} is not supported")
            return [0.0] * width
        return handler(self, node, node.get("space", "world"), width)

    def sample_node(self, node, width):
        desc = self.doc["textures"][node["texture"]]
        uv = self.values[node["uv"]]
        img = self.node("ShaderNodeTexImage", [("Vector", self.vector(uv[:2]))])
        img.hide = False
        path = self.resolve(desc["file"])
        try:
            image = bpy.data.images.load(path, check_existing=True)
            # Shadewire's ops convert from the authored colorspace: the texels must stay raw.
            image.colorspace_settings.name = "Non-Color"
            img.image = image
        except RuntimeError:
            self.warn(f"texture not found: {path}")
        modes = {desc["address_u"], desc["address_v"]}
        img.extension = next((ext for mode, ext in EXTENSIONS if mode in modes), "EXTEND")
        img.interpolation = INTERPOLATIONS.get(desc["filter"], "Linear")
        out = (self.split(img.outputs["Color"]) + [img.outputs["Alpha"]])[:max(width, 1)]
        if "constant" in modes:
            default = self.widen(constant(node), width)
            inside = 1.0
            for c in uv[:2]:
                inside = self.mul(inside, self.mul(self.math("GREATER_THAN", c, -1e-6), self.math("LESS_THAN", c, 1.0 + 1e-6)))
            out = [self.lerp(d, o, inside) for d, o in zip(default, out)]
        return out

    def stub_node(self, node, width):
        """A host stub's output: Blender cannot call host code, so it reads the output's default."""
        self.warn(f"host stub {node.get('name', '')} reads its defaults: Blender cannot call host code")
        return self.widen(constant(node), width)

    def lookup_node(self, node, width):
        """A table read at a run-time index (a hand-written noise's permutation table): the table as an N x 1 float
        image, one texel an entry, read with Closest interpolation at the texel of the index, truncated toward zero
        and clamped to the table as every back end does."""
        table = self.doc["tables"][node["table"]]
        count = len(table["values"])
        if count == 0:
            return [0.0] * width
        index = self.math("TRUNC", self.values[node["args"][0]][0])
        clamped = self.math("MINIMUM", self.math("MAXIMUM", index, 0.0), float(count - 1))
        u = self.math("DIVIDE", self.add(clamped, 0.5), float(count))
        img = self.node("ShaderNodeTexImage", [("Vector", self.vector([u, 0.5]))])
        img.hide = False
        img.image = self.table_image(node["table"], table)
        img.interpolation = "Closest"
        img.extension = "EXTEND"
        return (self.split(img.outputs["Color"]) + [img.outputs["Alpha"]])[:max(width, 1)]

    def table_image(self, index, table):
        """The image holding table `index`: 32-bit float, Non-Color, packed as OpenEXR (an 8-bit PNG would clamp
        entries past 1), reused by the material's other lookups and when the material is built again."""
        name = f"{self.material.name} table {index}"
        values = table["values"]
        image = bpy.data.images.get(name)
        if image is None or tuple(image.size) != (len(values), 1):
            image = bpy.data.images.new(name, len(values), 1, alpha=True, float_buffer=True)
        image.colorspace_settings.name = "Non-Color"
        pixels = []
        for value in values:
            comps = [float(x) for x in value] if isinstance(value, list) else [float(value)]
            pixels += (comps + [0.0, 0.0, 0.0])[:3] + [comps[3] if len(comps) > 3 else 1.0]
        image.pixels.foreach_set(pixels)
        image.file_format = "OPEN_EXR"
        image.pack()
        return image

    def op_node(self, node, width):
        if self.integers and node["type"] == "integer" and node["op"] in INTEGER_OPS:
            args = [self.values[a][0] for a in node.get("args", [])]
            result = INTEGER_OPS[node["op"]](self, node, args)
            if result is not None:
                return [result]
        handler = OPS.get(node["op"])
        if handler is None:
            self.warn(f"op {node['op']} is not supported; it reads as zero")
            return [0.0] * width
        args = [self.values[a] for a in node.get("args", [])]
        return handler(self, node, args, width)

    # ------------------------------------------------------------------ context reads

    def read_position(self, node, space, width):
        if space == "world":
            return self.split(self.single_node("geometry", "ShaderNodeNewGeometry").outputs["Position"], width)
        return self.split(self.single_node("texcoord", "ShaderNodeTexCoord").outputs["Object"], width)

    def read_normal(self, node, space, width):
        vec = self.single_node("geometry", "ShaderNodeNewGeometry").outputs["Normal"]
        if space != "world":
            vec = self.transform(vec, "NORMAL")
        return self.split(vec, width)

    def read_view_direction(self, node, space, width):
        """MaterialX's view direction points from the camera to the surface: Blender's Incoming, negated."""
        incoming = self.split(self.single_node("geometry", "ShaderNodeNewGeometry").outputs["Incoming"])
        view = [self.mul(c, -1.0) for c in incoming]
        if space != "world":
            return self.split(self.transform(self.vector(view), "VECTOR"), width)
        return view[:width]

    def uv_tangent(self):
        return self.single_node("tangent", "ShaderNodeTangent", direction_type="UV_MAP").outputs["Tangent"]

    def read_tangent(self, node, space, width):
        tangent = self.uv_tangent()
        return self.split(tangent if space == "world" else self.transform(tangent, "VECTOR"), width)

    def read_bitangent(self, node, space, width):
        normal = self.single_node("geometry", "ShaderNodeNewGeometry").outputs["Normal"]
        bitangent = self.node("ShaderNodeVectorMath", [(0, normal), (1, self.uv_tangent())],
                              operation="CROSS_PRODUCT").outputs[0]
        return self.split(bitangent if space == "world" else self.transform(bitangent, "VECTOR"), width)

    def read_texcoord(self, node, space, width):
        if node.get("index", 0) != 0:
            self.warn(f"texcoord index {node['index']} reads the active UV map")
        uv = self.split(self.single_node("uv", "ShaderNodeTexCoord").outputs["UV"], 2)
        return uv + [0.0] if width == 3 else self.widen(uv, width)

    def read_geomcolor(self, node, space, width):
        attr = self.single_node("color", "ShaderNodeVertexColor")
        return self.widen(self.split(attr.outputs["Color"]) + [attr.outputs["Alpha"]], width)

    def read_geomprop(self, node, space, width):
        attr = self.node("ShaderNodeAttribute", attribute_name=node.get("name", ""))
        attr.hide = False
        if width == 1:
            return [attr.outputs["Fac"]]
        return self.widen(self.split(attr.outputs["Vector"]), width)

    def read_clock(self, node, space, width):
        """`frame`, or `time` in seconds at 24 frames per second, through a driver."""
        n = self.node("ShaderNodeValue")
        n.hide = False
        n.label = node["read"]
        driver = n.outputs[0].driver_add("default_value").driver
        driver.expression = "frame" if node["read"] == "frame" else "frame / 24.0"
        return [n.outputs[0]]

    # ------------------------------------------------------------------ ops

    def op_ln(self, node, args, width):
        return self.each(width, lambda a: self.math("LOGARITHM", a, math.e), *args)

    def op_invert(self, node, args, width):
        return self.each(width, lambda a, amount: self.sub(amount, a), *args)

    def op_safe_power(self, node, args, width):
        def safe(a, b):
            return self.mul(self.math("SIGN", a), self.math("POWER", self.math("ABSOLUTE", a), b))

        return self.each(width, safe, *args)

    # ------------------------------------------------------------------ integers (Blender 5.3+)
    #
    # Integer Math in shader trees (Blender 5.3): 32-bit two's complement, a multiply wrapping, a float linked in
    # truncated toward zero, as the IR's integers are. Integer-typed ops build on it and stay exact past a float's
    # 24 bits; masks and shifts by constants get exact forms. Constants fold in Python with the same wrapping.

    def imath(self, op, *args):
        """An Integer Math node over `args` (sockets or numbers); folded when every one is a number."""
        if all(isinstance(a, (int, float)) for a in args):
            return float(INTEGER_FOLDS[op](*[wrap32(int(a)) for a in args]))
        links = [(i, a) for i, a in enumerate(args) if not isinstance(a, (int, float))]
        n = self.node("FunctionNodeIntegerMath", links, operation=op)
        for i, a in enumerate(args):
            if isinstance(a, (int, float)):
                n.inputs[i].default_value = wrap32(int(a))
        return n.outputs[0]

    def int_clamp(self, node, args):
        return self.imath("MINIMUM", self.imath("MAXIMUM", args[0], args[1]), args[2])

    def int_convert(self, node, args):
        """A float (or bool) to an integer: truncation toward zero, which a link into an integer socket does."""
        return self.imath("ADD", args[0], 0)

    @staticmethod
    def constant_int(x):
        return int(x) if isinstance(x, float) and x == int(x) else None

    def low_bits(self, x, k):
        """`x & (2^k - 1)`, `0 <= k <= 32`, exactly: a floored modulo by `2^k` (two's complement's answer for a
        negative `x` too); `2^31` is no 32-bit constant, so 31 bits are 30 bits and the bit above them."""
        if k >= 32:
            return x
        if k <= 30:
            return self.imath("FLOORED_MODULO", x, 1 << k)
        bit30 = self.imath("FLOORED_MODULO", self.imath("DIVIDE_FLOOR", x, 1 << 30), 2)
        return self.imath("MULTIPLY_ADD", bit30, 1 << 30, self.imath("FLOORED_MODULO", x, 1 << 30))

    def int_bitwise_and(self, node, args):
        for x, mask in ((args[0], args[1]), (args[1], args[0])):
            m = self.constant_int(mask)
            if m is not None and m >= -1 and ((m + 1) & m) == 0:
                return self.low_bits(x, 32 if m == -1 else m.bit_length())
        return None

    def shift_amount(self, args, name):
        k = self.constant_int(args[1])
        if k is None:
            self.warn(f"op {name} is supported only by a constant; it reads as zero")
        return None if k is None else k % 32

    def int_shift_left(self, node, args):
        k = self.shift_amount(args, "shift_left")
        if k is None:
            return 0.0
        # 2^31 is no 32-bit constant; -2^31 is the same multiplier modulo 2^32.
        return args[0] if k == 0 else self.imath("MULTIPLY", args[0], (1 << k) if k <= 30 else -(1 << 31))

    def int_shift_right(self, node, args):
        k = self.shift_amount(args, "shift_right")
        if k is None:
            return 0.0
        if k == 0:
            return args[0]
        if k <= 30:
            return self.imath("DIVIDE_FLOOR", args[0], 1 << k)
        return self.imath("DIVIDE_FLOOR", self.imath("DIVIDE_FLOOR", args[0], 1 << 30), 2)

    def int_shift_right_unsigned(self, node, args):
        """`x >>> k`: the arithmetic shift's low `32 - k` bits."""
        k = self.shift_amount(args, "shift_right_unsigned")
        if k is None:
            return 0.0
        if k == 0:
            return args[0]
        return self.low_bits(self.int_shift_right(node, args), 32 - k)

    # Integer bit ops, in the float math Blender's nodes have: exact for the forms tables and tilings use, while
    # values fit a float's 24-bit mantissa. Others (a run-time mask, `|`, `^`: hashes) read as zero, with a warning.

    def op_bitwise_and(self, node, args, width):
        """`x & (2^k - 1)` is `x` floored modulo `2^k`, which is two's complement's answer for negative `x` too."""
        a, b = args[0][0], args[1][0]
        for x, mask in ((a, b), (b, a)):
            if isinstance(mask, float) and mask >= 0 and mask == int(mask) and (int(mask) + 1) & int(mask) == 0:
                return [self.math("FLOORED_MODULO", x, mask + 1.0)]
        self.warn("op bitwise_and is supported only with a constant 2^k - 1 mask; it reads as zero")
        return [0.0]

    def shift(self, node, args, name, scale):
        a, k = args[0][0], args[1][0]
        if not isinstance(k, float):
            self.warn(f"op {name} is supported only by a constant; it reads as zero")
            return None
        return scale(a, float(2 ** (int(k) % 32)))

    def op_shift_left(self, node, args, width):
        return [self.shift(node, args, "shift_left", lambda a, p: self.mul(a, p)) or 0.0]

    def op_shift_right(self, node, args, width):
        """Arithmetic: floor division by `2^k`."""
        return [self.shift(node, args, "shift_right", lambda a, p: self.math("FLOOR", self.math("DIVIDE", a, p))) or 0.0]

    def op_shift_right_unsigned(self, node, args, width):
        """As the arithmetic shift for non-negative values; a negative one is first read as its unsigned 32-bit
        value, which a float holds only approximately."""
        def unsigned(a, p):
            positive = self.math("FLOORED_MODULO", a, 4294967296.0)
            return self.math("FLOOR", self.math("DIVIDE", positive, p))
        return [self.shift(node, args, "shift_right_unsigned", unsigned) or 0.0]

    def op_clamp(self, node, args, width):
        return self.each(width, lambda a, lo, hi: self.math("MINIMUM", self.math("MAXIMUM", a, lo), hi), *args)

    def op_mix(self, node, args, width):
        return self.each(width, lambda fg, bg, t: self.lerp(bg, fg, t), *args)

    def op_smoothstep(self, node, args, width):
        return self.each(width, lambda a, lo, hi: self.map_range(a, lo, hi, 0.0, 1.0, "SMOOTHSTEP"), *args)

    def op_remap(self, node, args, width):
        return self.each(width, lambda a, il, ih, ol, oh: self.map_range(a, il, ih, ol, oh, "LINEAR"), *args)

    def greater(self, a, b):
        return self.math("GREATER_THAN", a[0], b[0])

    def greater_eq(self, a, b):
        return self.sub(1.0, self.math("LESS_THAN", a[0], b[0]))

    def op_greater(self, node, args, width):
        return [self.greater(*args)]

    def op_greater_eq(self, node, args, width):
        return [self.greater_eq(*args)]

    def op_equal(self, node, args, width):
        return [self.equal(*args)]

    def picking(condition):
        """An `if_*` op: `in1` where `condition(value1, value2)` holds, else `in2`."""

        def op(self, node, args, width):
            cond = condition(self, args[0], args[1])
            return self.each(width, lambda a, b: self.lerp(b, a, cond), args[2], args[3])

        return op

    def op_switch(self, node, args, width):
        """The first `in<k>` whose k exceeds `which`."""
        which = args[-1][0]
        result = self.widen(args[-2], width) if len(args) > 1 else [0.0] * width
        for k in range(len(args) - 2, 0, -1):
            cond = self.math("LESS_THAN", which, float(k))
            result = [self.lerp(r, c, cond) for r, c in zip(result, self.widen(args[k - 1], width))]
        return result

    def op_and(self, node, args, width):
        return [self.mul(args[0][0], args[1][0])]

    def op_or(self, node, args, width):
        return [self.math("MAXIMUM", args[0][0], args[1][0])]

    def op_not(self, node, args, width):
        return [self.sub(1.0, args[0][0])]

    def op_extract(self, node, args, width):
        return [args[0][node["index"]]]

    def op_combine(self, node, args, width):
        return [c for a in args for c in a][:width]

    def op_convert(self, node, args, width):
        return self.widen(args[0], width)

    def op_luminance(self, node, args, width):
        rgb, coeffs = args
        lum = self.add(self.add(self.mul(rgb[0], coeffs[0]), self.mul(rgb[1], coeffs[1])), self.mul(rgb[2], coeffs[2]))
        return [lum] * 3 + rgb[3:4]

    def op_rgb_to_hsv(self, node, args, width):
        src = args[0]
        sep = self.node("ShaderNodeSeparateColor", [(0, self.vector(src[:3]))], mode="HSV")
        return list(sep.outputs[:3]) + src[3:4]

    def op_hsv_to_rgb(self, node, args, width):
        src = args[0]
        comb = self.node("ShaderNodeCombineColor", list(enumerate(src[:3])), mode="HSV")
        return self.split(comb.outputs[0]) + src[3:4]

    def vector_op(operation, output=0, scalar=False):
        """A Vector Math op; `scalar` ones read its Value output."""

        def op(self, node, args, width):
            n = self.vmath(operation, *args)
            return [n.outputs["Value"]] if scalar else self.split(n.outputs[output], width)

        return op

    def op_rotate2d(self, node, args, width):
        v, amount = args[0], args[1][0]
        radians = self.mul(amount, math.pi / 180.0)
        s, c = self.math("SINE", radians), self.math("COSINE", radians)
        return [self.add(self.mul(c, v[0]), self.mul(s, v[1])), self.sub(self.mul(c, v[1]), self.mul(s, v[0]))]

    def op_transform(self, node, args, width):
        src, dst = SPACES[node["from"]], SPACES[node["to"]]
        if src == dst:
            return args[0][:width]
        vec = self.transform(self.vector(args[0]), node["transform_kind"].upper(), src, dst)
        return self.split(vec, width)

    def op_normal_map(self, node, args, width):
        """MaterialX normalmap: decode, scale x and y, bring to the frame, normalize."""
        value, scale, normal, tangent, bitangent = args
        scale = self.widen(scale, 2)
        v = [self.math("MULTIPLY_ADD", c, 2.0, -1.0) for c in value[:3]]
        out = []
        for k in range(3):
            term = self.mul(self.mul(tangent[k], v[0]), scale[0])
            term = self.add(term, self.mul(self.mul(bitangent[k], v[1]), scale[1]))
            out.append(self.add(term, self.mul(normal[k], v[2])))
        return self.split(self.vmath("NORMALIZE", out).outputs[0])

    def op_zero(self, node, args, width):
        """Screen-space derivatives: Blender's shader nodes have none."""
        return [0.0] * width

    def approximate(self, node):
        self.warn(f"{node['op']} uses Blender's noise (similar, not identical)")

    def noise_texture(self, coord, dimensions, width, **inputs):
        """Blender's Noise Texture, signed like MaterialX's Perlin noise (-1..1)."""
        extra = [(key.capitalize(), value) for key, value in inputs.items()]
        tex = self.node("ShaderNodeTexNoise", [("Vector", self.vector(coord)), ("Scale", 1.0), *extra],
                        noise_dimensions=dimensions)
        raw = [tex.outputs["Fac"]] if width == 1 else self.split(tex.outputs["Color"], width)
        return [self.math("MULTIPLY_ADD", r, 2.0, -1.0) for r in raw]

    def perlin(dimensions):
        def op(self, node, args, width):
            self.approximate(node)
            amplitude, pivot, coord = args
            signed = self.noise_texture(coord, dimensions, width, detail=0.0)
            return self.each(width, lambda n, a, p: self.math("MULTIPLY_ADD", n, a, p), signed, amplitude, pivot)

        return op

    def fractal(dimensions):
        def op(self, node, args, width):
            self.approximate(node)
            amplitude, octaves, lacunarity, diminish, coord = args
            signed = self.noise_texture(coord, dimensions, width, detail=self.sub(octaves[0], 1.0),
                                        roughness=diminish[0], lacunarity=lacunarity[0])
            return self.each(width, self.mul, signed, amplitude)

        return op

    def cell(dimensions):
        def op(self, node, args, width):
            self.approximate(node)
            coord = [self.math("FLOOR", c) for c in args[0]]
            tex = self.node("ShaderNodeTexWhiteNoise", [("Vector", self.vector(coord))], noise_dimensions=dimensions)
            return [tex.outputs["Value"]] if width == 1 else self.split(tex.outputs["Color"], width)

        return op

    def worley(dimensions):
        """Style 0: the F1 distance, vector results F2 for the other components. Style 1: the nearest cell's random
        value (Voronoi's color). MaterialX jitters a cell's point about its centre, `0.5 + (r - 0.5) * jitter`,
        Blender from its corner, `r * randomness`: the coordinate moves by the difference, `0.5 - 0.5 * jitter`."""

        def op(self, node, args, width):
            self.approximate(node)
            coord, jitter = args[0], args[1][0]
            style = args[2][0] if len(args) > 2 else 0.0
            if not isinstance(style, float):
                self.warn(f"op {node['op']} is supported only with a constant style; it reads as distances")
                style = 0.0
            shift = self.sub(0.5, self.mul(jitter, 0.5))
            moved = [self.sub(c, shift) for c in coord]

            def voronoi(feature):
                return self.node("ShaderNodeTexVoronoi", [("Vector", self.vector(moved)), ("Randomness", jitter)],
                                 voronoi_dimensions=dimensions, feature=feature)

            if style == 1.0:
                color = voronoi("F1").outputs["Color"]
                return self.split(color, width)
            f1 = voronoi("F1").outputs["Distance"]
            if width == 1:
                return [f1]
            f2 = voronoi("F2").outputs["Distance"]
            return [f1, f2, f2][:width]

        return op

    # ------------------------------------------------------------------ lobes

    def lobe_diffuse(self, lobe):
        color = lobe.tinted(lobe.get("color", 3, [1.0]))
        s = lobe.shader("ShaderNodeBsdfDiffuse", [("Color", self.vector(color)), ("Roughness", lobe.get("roughness", 1, [0.0])[0])])
        return s, color

    def lobe_translucent(self, lobe):
        color = lobe.tinted(lobe.get("color", 3, [1.0]))
        return lobe.shader("ShaderNodeBsdfTranslucent", [("Color", self.vector(color))]), color

    def lobe_subsurface(self, lobe):
        color = lobe.tinted(lobe.get("color", 3, [1.0]))
        s = lobe.shader("ShaderNodeSubsurfaceScattering",
                        [("Color", self.vector(color)), ("Scale", 1.0), ("Radius", self.vector(lobe.get("radius", 3, [1.0]))),
                         ("Anisotropy", lobe.get("anisotropy", 1, [0.0])[0])], falloff="RANDOM_WALK")
        return s, color

    def lobe_sheen(self, lobe):
        color = lobe.tinted(lobe.get("color", 3, [1.0]))
        mode = lobe.settings.get("mode", "conty_kulla")
        s = lobe.shader("ShaderNodeBsdfSheen", [("Color", self.vector(color)), ("Roughness", lobe.get("roughness", 1, [0.3])[0])],
                        distribution="MICROFIBER" if mode == "zeltner" else "ASHIKHMIN")
        return s, [self.mul(c, 0.2) for c in color]

    def lobe_dielectric(self, lobe):
        """`R`: Glossy times Fresnel; `T`: Refraction times one minus Fresnel; `RT`: Glass."""
        ior = lobe.get("ior", 1, [1.5])[0]
        rough = lobe.roughness()
        fresnel = self.node("ShaderNodeFresnel", [("IOR", ior)])
        if lobe.normal is not None:
            self.set_input(fresnel.inputs["Normal"], lobe.normal)
        f = fresnel.outputs[0]
        tint = lobe.tinted(lobe.get("tint", 3, [1.0]))
        reflected = [self.mul(c, f) for c in tint]
        mode = lobe.settings.get("scatter_mode", "R")
        if mode == "R":
            s = lobe.shader("ShaderNodeBsdfGlossy", [("Color", self.vector(reflected)), ("Roughness", rough)], distribution="GGX")
        elif mode == "T":
            passed = [self.mul(c, self.sub(1.0, f)) for c in tint]
            s = lobe.shader("ShaderNodeBsdfRefraction", [("Color", self.vector(passed)), ("Roughness", rough), ("IOR", ior)],
                            distribution="GGX")
        else:
            s = lobe.shader("ShaderNodeBsdfGlass", [("Color", self.vector(tint)), ("Roughness", rough), ("IOR", ior)],
                            distribution="GGX")
        return s, reflected

    def lobe_conductor(self, lobe):
        s = lobe.shader("ShaderNodeBsdfMetallic",
                        [("IOR", self.vector(lobe.get("ior", 3, [0.18, 0.42, 1.37]))),
                         ("Extinction", self.vector(lobe.get("extinction", 3, [3.42, 2.35, 1.77]))),
                         ("Roughness", lobe.roughness())], fresnel_type="PHYSICAL_CONDUCTOR", distribution="GGX")
        return lobe.scaled(s), lobe.w

    def lobe_schlick(self, lobe):
        """Reflection through the Metallic BSDF's F82 model; transmission through Glass at the IOR of `color0`."""
        color0 = lobe.get("color0", 3, [1.0])
        rough = lobe.roughness()
        if lobe.settings.get("scatter_mode", "R") == "R":
            s = lobe.shader("ShaderNodeBsdfMetallic",
                            [("Base Color", self.vector(color0)), ("Edge Tint", self.vector(lobe.get("color82", 3, [1.0]))),
                             ("Roughness", rough)], fresnel_type="F82", distribution="GGX")
        else:
            root = self.math("SQRT", self.math("MINIMUM", self.luminance(color0), 0.99))
            ior = self.math("DIVIDE", self.add(1.0, root), self.sub(1.0, root))
            s = lobe.shader("ShaderNodeBsdfGlass", [("Color", self.vector(lobe.get("color90", 3, [1.0]))), ("Roughness", rough),
                                                    ("IOR", ior)], distribution="GGX")
        return lobe.scaled(s), [self.mul(c, x) for c, x in zip(color0, lobe.w)]

    def lobe_volume(self, lobe):
        """Volumes are not translated: the surface above them shades alone."""
        return None, BLACK

    # ------------------------------------------------------------------ closures

    def black_shader(self):
        if self.black is None:
            self.black = self.node("ShaderNodeEmission", [("Strength", 0.0)])
            self.black.hide = False
        return self.black.outputs[0]

    def scaled(self, shader, weight):
        """`shader` times a scalar weight, through a Mix Shader with black."""
        if weight == 1.0:
            return shader
        mix = self.node("ShaderNodeMixShader", [(0, weight), (1, self.black_shader()), (2, shader)])
        mix.hide = False
        return mix.outputs[0]

    def closure(self, index):
        return self.doc["closure"]["nodes"][index]

    def bsdf(self, index, weight, out):
        """Appends the shaders of closure node `index` under `weight` to `out`; returns their albedo."""
        node = self.closure(index)
        return CLOSURE_OPS[node["op"]](self, node, weight, out)

    def bsdf_empty(self, node, weight, out):
        """The side of a mix (or a layer's top) that scatters nothing: no shader, no albedo, so a layer's base keeps
        its whole weight."""
        return BLACK

    def bsdf_lobe(self, node, weight, out):
        handler = LOBES.get(node["kind"])
        if handler is None:
            self.warn(f"lobe {node['kind']} is not supported; it shades as nothing")
            return BLACK
        shader, albedo = handler(self, Lobe(self, node, weight))
        if shader is not None:
            out.append(shader)
        return albedo

    def bsdf_layer(self, node, weight, out):
        top = self.bsdf(node["top"], weight, out)
        below = [self.math("MAXIMUM", self.sub(w, a), 0.0) for w, a in zip(weight, top)]
        base = self.bsdf(node["base"], below, out)
        return [self.add(t, b) for t, b in zip(top, base)]

    def mix_weight(self, node):
        m = self.field(node["mix"], 1)[0]
        return self.math("MINIMUM", self.math("MAXIMUM", m, 0.0), 1.0)

    def bsdf_mix(self, node, weight, out):
        m = self.mix_weight(node)
        fg = self.bsdf(node["fg"], [self.mul(w, m) for w in weight], out)
        bg = self.bsdf(node["bg"], [self.mul(w, self.sub(1.0, m)) for w in weight], out)
        return [self.add(a, b) for a, b in zip(fg, bg)]

    def bsdf_add(self, node, weight, out):
        a = self.bsdf(node["in1"], weight, out)
        b = self.bsdf(node["in2"], weight, out)
        return [self.add(x, y) for x, y in zip(a, b)]

    def bsdf_multiply(self, node, weight, out):
        scale = self.field(node["in2"], 3)
        return self.bsdf(node["in1"], [self.mul(w, s) for w, s in zip(weight, scale)], out)

    def emission(self, index):
        """The emission of closure node `index`, three components."""
        node = self.closure(index)
        return EMISSION_OPS[node["op"]](self, node)

    def emission_empty(self, node):
        return BLACK

    def emission_lobe(self, node):
        handler = EMITTERS.get(node["kind"])
        if handler is None:
            self.warn(f"emitter {node['kind']} is not supported")
            return BLACK
        return handler(self, node)

    def emission_mix(self, node):
        m = self.field(node["mix"], 1)[0]
        return [self.lerp(b, f, m) for f, b in zip(self.emission(node["fg"]), self.emission(node["bg"]))]

    def emission_add(self, node):
        return [self.add(x, y) for x, y in zip(self.emission(node["in1"]), self.emission(node["in2"]))]

    def emission_layer(self, node):
        return [self.add(x, y) for x, y in zip(self.emission(node["top"]), self.emission(node["base"]))]

    def emission_multiply(self, node):
        scale = self.field(node["in2"], 3)
        return [self.mul(e, s) for e, s in zip(self.emission(node["in1"]), scale)]

    def emitter_input(self, node, key, width, fallback):
        inputs = node["inputs"]
        return self.field(inputs[key], width) if key in inputs else self.widen(fallback, width)

    def emitter_uniform(self, node):
        return self.emitter_input(node, "color", 3, WHITE)

    def emitter_schlick(self, node):
        """`base` shaped by mix(color0, color90, facing ^ exponent)."""
        closures = node.get("closures", {})
        base = self.emission(closures["base"]) if "base" in closures else BLACK
        facing = self.single_node("layer_weight", "ShaderNodeLayerWeight").outputs["Facing"]
        t = self.math("POWER", facing, self.emitter_input(node, "exponent", 1, [5.0])[0])
        c0 = self.emitter_input(node, "color0", 3, WHITE)
        c90 = self.emitter_input(node, "color90", 3, WHITE)
        return [self.mul(b, self.lerp(a, z, t)) for b, a, z in zip(base, c0, c90)]

    # ------------------------------------------------------------------ the surface

    def emission_shader(self, color):
        e = self.node("ShaderNodeEmission", [("Color", self.vector(color)), ("Strength", 1.0)])
        e.hide = False
        return e.outputs[0]

    def model_surface(self):
        """The closure tree: its lobes, its emission, its opacity."""
        closure = self.doc.get("closure") or {}
        shaders = []
        if closure.get("bsdf") is not None:
            self.bsdf(closure["bsdf"], WHITE, shaders)
        if closure.get("edf") is not None:
            color = self.emission(closure["edf"])
            if any(c != 0.0 for c in color):
                shaders.append(self.emission_shader(color))
        opacity = self.field(closure["opacity"], 1)[0] if closure.get("opacity") else 1.0
        return shaders, opacity

    def model_unlit(self):
        color = [self.mul(e, c) for e, c in zip(self.field("emission", 3), self.field("emission_color", 3))]
        return [self.emission_shader(color)], self.field("opacity", 1)[0]

    # ------------------------------------------------------------------ named models as a Principled BSDF

    def model_value(self, name, width, fallback):
        """A field of the model at `width`, or `fallback` when the model lacks it."""
        value = self.field(name, width)
        return value if value is not None else self.widen(fallback, width)

    def principled(self, sockets):
        """A Principled BSDF with `sockets` (input name -> components, or None to leave the default) set, alpha
        included; (its output, opacity 1). An input this Blender's Principled BSDF lacks is left out, with a
        warning unless it is one newer versions added."""
        n = self.tree.nodes.new("ShaderNodeBsdfPrincipled")
        n.hide = False
        depth = 0
        for name, value in sockets.items():
            if value is None:
                continue
            if name not in n.inputs:
                if name not in NEWER_PRINCIPLED_INPUTS:
                    self.warn(f"this Blender's Principled BSDF has no {name} input; it is left out")
                continue
            depth = max(depth, self.set_input(n.inputs[name], value[0] if len(value) == 1 else self.vector(value)))
        self.place(n, depth + 1)
        return [n.outputs[0]], 1.0

    def optional(self, name, width=3):
        """A field linked only when the model has it (normals and tangents: unlinked, the node uses its own)."""
        return self.field(name, width)

    def tinted_base(self, base, *tints):
        """Blender's Principled BSDF tints subsurface and transmission with the base color: `base` moved toward
        each (color, weight) as far as its weight."""
        for color, weight in tints:
            base = self.each(3, self.lerp, base, color, weight)
        return base

    def model_standard_surface(self):
        f = self.model_value
        base = self.each(3, self.mul, f("base_color", 3, [0.8]), f("base", 1, [1.0]))
        base = self.tinted_base(base, (f("subsurface_color", 3, [1.0]), f("subsurface", 1, [0.0])),
                                (f("transmission_color", 3, [1.0]), f("transmission", 1, [0.0])))
        dispersion = f("transmission_dispersion", 1, [0.0])
        return self.principled({
            "Base Color": base,
            "Metallic": f("metalness", 1, [0.0]),
            "Roughness": f("specular_roughness", 1, [0.2]),
            "IOR": f("specular_IOR", 1, [1.5]),
            "Alpha": [self.luminance(f("opacity", 3, [1.0]))],
            "Normal": self.optional("normal"),
            "Diffuse Roughness": f("diffuse_roughness", 1, [0.0]),
            "Subsurface Weight": f("subsurface", 1, [0.0]),
            "Subsurface Radius": f("subsurface_radius", 3, [1.0]),
            "Subsurface Scale": f("subsurface_scale", 1, [1.0]),
            "Subsurface Anisotropy": f("subsurface_anisotropy", 1, [0.0]),
            # Blender's 0.5 is the IOR's own reflectance, standard_surface's 1.
            "Specular IOR Level": [self.mul(f("specular", 1, [1.0])[0], 0.5)],
            "Specular Tint": f("specular_color", 3, [1.0]),
            "Anisotropic": f("specular_anisotropy", 1, [0.0]),
            "Anisotropic Rotation": f("specular_rotation", 1, [0.0]),
            "Tangent": self.optional("tangent"),
            "Transmission Weight": f("transmission", 1, [0.0]),
            # standard_surface's dispersion is an Abbe number, 0 for none (Blender 5.3 has the inputs).
            "Transmission Dispersion Scale": [self.math("GREATER_THAN", dispersion[0], 0.0)],
            "Transmission Dispersion Abbe Number": dispersion,
            "Coat Weight": f("coat", 1, [0.0]),
            "Coat Roughness": f("coat_roughness", 1, [0.1]),
            "Coat IOR": f("coat_IOR", 1, [1.5]),
            "Coat Tint": f("coat_color", 3, [1.0]),
            "Coat Normal": self.optional("coat_normal"),
            "Sheen Weight": f("sheen", 1, [0.0]),
            "Sheen Roughness": f("sheen_roughness", 1, [0.3]),
            "Sheen Tint": f("sheen_color", 3, [1.0]),
            "Emission Color": f("emission_color", 3, [1.0]),
            "Emission Strength": f("emission", 1, [0.0]),
            "Thin Film Thickness": f("thin_film_thickness", 1, [0.0]),
            "Thin Film IOR": f("thin_film_IOR", 1, [1.5]),
        })

    def model_open_pbr(self):
        f = self.model_value
        base = self.each(3, self.mul, f("base_color", 3, [0.8]), f("base_weight", 1, [1.0]))
        base = self.tinted_base(base, (f("subsurface_color", 3, [0.8]), f("subsurface_weight", 1, [0.0])),
                                (f("transmission_color", 3, [1.0]), f("transmission_weight", 1, [0.0])))
        film = self.mul(f("thin_film_thickness", 1, [0.5])[0], f("thin_film_weight", 1, [0.0])[0])
        return self.principled({
            "Base Color": base,
            "Metallic": f("base_metalness", 1, [0.0]),
            "Roughness": f("specular_roughness", 1, [0.3]),
            "IOR": f("specular_ior", 1, [1.5]),
            "Alpha": f("geometry_opacity", 1, [1.0]),
            "Normal": self.optional("geometry_normal"),
            "Diffuse Roughness": f("base_diffuse_roughness", 1, [0.0]),
            "Subsurface Weight": f("subsurface_weight", 1, [0.0]),
            "Subsurface Radius": f("subsurface_radius_scale", 3, [1.0]),
            "Subsurface Scale": f("subsurface_radius", 1, [1.0]),
            "Subsurface Anisotropy": f("subsurface_scatter_anisotropy", 1, [0.0]),
            "Specular IOR Level": [self.mul(f("specular_weight", 1, [1.0])[0], 0.5)],
            "Specular Tint": f("specular_color", 3, [1.0]),
            "Anisotropic": f("specular_roughness_anisotropy", 1, [0.0]),
            "Tangent": self.optional("geometry_tangent"),
            "Transmission Weight": f("transmission_weight", 1, [0.0]),
            "Transmission Dispersion Scale": f("transmission_dispersion_scale", 1, [0.0]),
            "Transmission Dispersion Abbe Number": f("transmission_dispersion_abbe_number", 1, [20.0]),
            "Coat Weight": f("coat_weight", 1, [0.0]),
            "Coat Roughness": f("coat_roughness", 1, [0.0]),
            "Coat IOR": f("coat_ior", 1, [1.6]),
            "Coat Tint": f("coat_color", 3, [1.0]),
            "Coat Normal": self.optional("geometry_coat_normal"),
            "Sheen Weight": f("fuzz_weight", 1, [0.0]),
            "Sheen Roughness": f("fuzz_roughness", 1, [0.5]),
            "Sheen Tint": f("fuzz_color", 3, [1.0]),
            # Luminance times color, as MaterialX's open_pbr_surface graph emits.
            "Emission Color": f("emission_color", 3, [1.0]),
            "Emission Strength": f("emission_luminance", 1, [0.0]),
            # OpenPBR's thickness is in micrometres, Blender's in nanometres.
            "Thin Film Thickness": [self.mul(film, 1000.0)],
            "Thin Film IOR": f("thin_film_ior", 1, [1.4]),
        })

    def model_gltf_pbr(self):
        f = self.model_value
        # alpha_mode: 0 opaque, 1 mask (alpha_cutoff), 2 blend.
        mode = f("alpha_mode", 1, [0.0])[0]
        alpha = f("alpha", 1, [1.0])[0]
        masked = self.math("GREATER_THAN", alpha, self.sub(f("alpha_cutoff", 1, [0.5])[0], 1e-6))
        alpha = self.lerp(alpha, masked, self.math("COMPARE", mode, 1.0, 0.5))
        alpha = self.lerp(alpha, 1.0, self.math("COMPARE", mode, 0.0, 0.5))
        rotation = self.mul(f("anisotropy_rotation", 1, [0.0])[0], 1.0 / (2.0 * math.pi))
        film = self.mul(f("iridescence_thickness", 1, [100.0])[0], f("iridescence", 1, [0.0])[0])
        # glTF's occlusion is for the host's ambient light: the Principled BSDF has no input for it.
        return self.principled({
            "Base Color": f("base_color", 3, [1.0]),
            "Metallic": f("metallic", 1, [1.0]),
            "Roughness": f("roughness", 1, [1.0]),
            "IOR": f("ior", 1, [1.5]),
            "Alpha": [alpha],
            "Normal": self.optional("normal"),
            "Specular IOR Level": [self.mul(f("specular", 1, [1.0])[0], 0.5)],
            "Specular Tint": f("specular_color", 3, [1.0]),
            "Anisotropic": f("anisotropy_strength", 1, [0.0]),
            "Anisotropic Rotation": [rotation],
            "Tangent": self.optional("tangent"),
            "Transmission Weight": f("transmission", 1, [0.0]),
            "Coat Weight": f("clearcoat", 1, [0.0]),
            "Coat Roughness": f("clearcoat_roughness", 1, [0.0]),
            "Coat Normal": self.optional("clearcoat_normal"),
            # The sheen's color is its strength: black leaves it out.
            "Sheen Weight": [1.0],
            "Sheen Roughness": f("sheen_roughness", 1, [0.0]),
            "Sheen Tint": f("sheen_color", 3, [0.0]),
            "Emission Color": f("emissive", 3, [0.0]),
            "Emission Strength": f("emissive_strength", 1, [1.0]),
            "Thin Film Thickness": [film],
            "Thin Film IOR": f("iridescence_ior", 1, [1.3]),
        })

    def sum_shaders(self, shaders):
        if not shaders:
            return self.black_shader()
        total = shaders[0]
        for s in shaders[1:]:
            add = self.node("ShaderNodeAddShader", [(0, total), (1, s)])
            add.hide = False
            total = add.outputs[0]
        return total

    def build_surface(self):
        handler = MODELS.get(self.doc["model"])
        if handler is None:
            self.warn(f"model {self.doc['model']} is not supported")
            shaders, opacity = [], 1.0
        else:
            shaders, opacity = handler(self)
        surface = self.sum_shaders(shaders)
        if opacity != 1.0:
            clear = self.node("ShaderNodeBsdfTransparent")
            clear.hide = False
            mix = self.node("ShaderNodeMixShader", [(0, opacity), (1, clear.outputs[0]), (2, surface)])
            mix.hide = False
            surface = mix.outputs[0]
        self.node("ShaderNodeOutputMaterial", [("Surface", surface)]).hide = False

    def build(self):
        self.build_values()
        self.build_surface()
        return self.warnings


def constant(node):
    """A node's `value` as components (booleans as 0 and 1)."""
    v = node.get("value")
    if isinstance(v, bool):
        return [1.0 if v else 0.0]
    if isinstance(v, (int, float)):
        return [float(v)]
    return [float(x) for x in v]


def integer_op(operation):
    """An integer op that is one Integer Math node."""

    def op(self, node, args):
        return self.imath(operation, *args)

    return op


def math_op(operation):
    """An op that is one Math node per component."""

    def op(self, node, args, width):
        return self.each(width, lambda *a: self.math(operation, *a), *args)

    return op


def component_op(method):
    """An op that is a Builder helper per component (`add`, `sub`, `mul` fold their identities)."""

    def op(self, node, args, width):
        return self.each(width, getattr(self, method), *args)

    return op


# The address modes in order of precedence (one mode per image in Blender), then the filters.
EXTENSIONS = (("periodic", "REPEAT"), ("mirror", "MIRROR"), ("constant", "CLIP"))
INTERPOLATIONS = {"closest": "Closest", "cubic": "Cubic", "linear": "Linear"}

# The IR's integer ops on Integer Math (Blender 5.3+); an op missing here, or a handler answering None, builds as
# float math.
INTEGER_OPS = {
    "add": integer_op("ADD"),
    "subtract": integer_op("SUBTRACT"),
    "multiply": integer_op("MULTIPLY"),
    "divide": integer_op("DIVIDE"),
    "modulo": integer_op("FLOORED_MODULO"),
    "min": integer_op("MINIMUM"),
    "max": integer_op("MAXIMUM"),
    "absval": integer_op("ABSOLUTE"),
    "sign": integer_op("SIGN"),
    "clamp": Builder.int_clamp,
    "convert": Builder.int_convert,
    "bitwise_and": Builder.int_bitwise_and,
    "shift_left": Builder.int_shift_left,
    "shift_right": Builder.int_shift_right,
    "shift_right_unsigned": Builder.int_shift_right_unsigned,
}

NODE_KINDS = {
    "const": Builder.const_node,
    "uniform": Builder.uniform_node,
    "context": Builder.context_node,
    "sample": Builder.sample_node,
    "op": Builder.op_node,
    "lookup": Builder.lookup_node,
    "stub": Builder.stub_node,
}

CONTEXT_READS = {
    "position": Builder.read_position,
    "normal": Builder.read_normal,
    "view_direction": Builder.read_view_direction,
    "tangent": Builder.read_tangent,
    "bitangent": Builder.read_bitangent,
    "texcoord": Builder.read_texcoord,
    "geomcolor": Builder.read_geomcolor,
    "geomprop": Builder.read_geomprop,
    "time": Builder.read_clock,
    "frame": Builder.read_clock,
}

OPS = {
    "bitwise_and": Builder.op_bitwise_and,
    "shift_left": Builder.op_shift_left,
    "shift_right": Builder.op_shift_right,
    "shift_right_unsigned": Builder.op_shift_right_unsigned,
    "add": component_op("add"),
    "subtract": component_op("sub"),
    "multiply": component_op("mul"),
    "divide": math_op("DIVIDE"),
    "modulo": math_op("FLOORED_MODULO"),
    "absval": math_op("ABSOLUTE"),
    "sign": math_op("SIGN"),
    "floor": math_op("FLOOR"),
    "ceil": math_op("CEIL"),
    "round": math_op("ROUND"),
    "fract": math_op("FRACT"),
    "power": math_op("POWER"),
    "sqrt": math_op("SQRT"),
    "exp": math_op("EXPONENT"),
    "min": math_op("MINIMUM"),
    "max": math_op("MAXIMUM"),
    "sin": math_op("SINE"),
    "cos": math_op("COSINE"),
    "tan": math_op("TANGENT"),
    "asin": math_op("ARCSINE"),
    "acos": math_op("ARCCOSINE"),
    "atan2": math_op("ARCTAN2"),
    "ln": Builder.op_ln,
    "invert": Builder.op_invert,
    "safe_power": Builder.op_safe_power,
    "clamp": Builder.op_clamp,
    "mix": Builder.op_mix,
    "smoothstep": Builder.op_smoothstep,
    "remap": Builder.op_remap,
    "greater": Builder.op_greater,
    "greater_eq": Builder.op_greater_eq,
    "equal": Builder.op_equal,
    "if_greater": Builder.picking(Builder.greater),
    "if_greater_eq": Builder.picking(Builder.greater_eq),
    "if_equal": Builder.picking(Builder.equal),
    "switch": Builder.op_switch,
    "and": Builder.op_and,
    "or": Builder.op_or,
    "not": Builder.op_not,
    "extract": Builder.op_extract,
    "combine": Builder.op_combine,
    "convert": Builder.op_convert,
    "luminance": Builder.op_luminance,
    "rgb_to_hsv": Builder.op_rgb_to_hsv,
    "hsv_to_rgb": Builder.op_hsv_to_rgb,
    "normalize": Builder.vector_op("NORMALIZE"),
    "magnitude": Builder.vector_op("LENGTH", scalar=True),
    "distance": Builder.vector_op("DISTANCE", scalar=True),
    "dot_product": Builder.vector_op("DOT_PRODUCT", scalar=True),
    "cross_product": Builder.vector_op("CROSS_PRODUCT"),
    "rotate2d": Builder.op_rotate2d,
    "transform": Builder.op_transform,
    "normal_map": Builder.op_normal_map,
    "noise2d": Builder.perlin("2D"),
    "noise3d": Builder.perlin("3D"),
    "fractal2d": Builder.fractal("2D"),
    "fractal3d": Builder.fractal("3D"),
    "cell_noise2d": Builder.cell("2D"),
    "cell_noise3d": Builder.cell("3D"),
    "worley_noise2d": Builder.worley("2D"),
    "worley_noise3d": Builder.worley("3D"),
    "dpdx": Builder.op_zero,
    "dpdy": Builder.op_zero,
}

LOBES = {
    "oren_nayar_diffuse_bsdf": Builder.lobe_diffuse,
    "burley_diffuse_bsdf": Builder.lobe_diffuse,
    "translucent_bsdf": Builder.lobe_translucent,
    "subsurface_bsdf": Builder.lobe_subsurface,
    "sheen_bsdf": Builder.lobe_sheen,
    "dielectric_bsdf": Builder.lobe_dielectric,
    "conductor_bsdf": Builder.lobe_conductor,
    "generalized_schlick_bsdf": Builder.lobe_schlick,
    "anisotropic_vdf": Builder.lobe_volume,
    "absorption_vdf": Builder.lobe_volume,
}

CLOSURE_OPS = {
    "empty": Builder.bsdf_empty,
    "lobe": Builder.bsdf_lobe,
    "layer": Builder.bsdf_layer,
    "mix": Builder.bsdf_mix,
    "add": Builder.bsdf_add,
    "multiply": Builder.bsdf_multiply,
}

EMISSION_OPS = {
    "empty": Builder.emission_empty,
    "lobe": Builder.emission_lobe,
    "layer": Builder.emission_layer,
    "mix": Builder.emission_mix,
    "add": Builder.emission_add,
    "multiply": Builder.emission_multiply,
}

EMITTERS = {
    "uniform_edf": Builder.emitter_uniform,
    "generalized_schlick_edf": Builder.emitter_schlick,
}

MODELS = {
    "surface": Builder.model_surface,
    "surface_unlit": Builder.model_unlit,
    "standard_surface": Builder.model_standard_surface,
    "open_pbr_surface": Builder.model_open_pbr,
    "gltf_pbr": Builder.model_gltf_pbr,
}

# Principled BSDF inputs newer than Blender 4.2: left out without a warning where they are missing.
NEWER_PRINCIPLED_INPUTS = {"Diffuse Roughness", "Thin Film Thickness", "Thin Film IOR", "Transmission Dispersion Scale",
                           "Transmission Dispersion Abbe Number"}

# Math over constants, folded in Python instead of making a node; a None result leaves it to a node.
FOLDS = {
    "ADD": lambda a: a[0] + a[1],
    "SUBTRACT": lambda a: a[0] - a[1],
    "MULTIPLY": lambda a: a[0] * a[1],
    "DIVIDE": lambda a: a[0] / a[1] if a[1] != 0.0 else 0.0,
    "MULTIPLY_ADD": lambda a: a[0] * a[1] + a[2],
    "MINIMUM": lambda a: min(a[0], a[1]),
    "MAXIMUM": lambda a: max(a[0], a[1]),
    "SQRT": lambda a: math.sqrt(a[0]) if a[0] > 0.0 else 0.0,
    "POWER": lambda a: a[0] ** a[1] if a[0] >= 0.0 else None,
    "SINE": lambda a: math.sin(a[0]),
    "COSINE": lambda a: math.cos(a[0]),
    "ABSOLUTE": lambda a: abs(a[0]),
    "SIGN": lambda a: float((a[0] > 0) - (a[0] < 0)),
    "FLOOR": lambda a: float(math.floor(a[0])),
    "TRUNC": lambda a: float(math.trunc(a[0])),
    "FLOORED_MODULO": lambda a: a[0] - a[1] * math.floor(a[0] / a[1]) if a[1] != 0.0 else 0.0,
    "GREATER_THAN": lambda a: 1.0 if a[0] > a[1] else 0.0,
    "LESS_THAN": lambda a: 1.0 if a[0] < a[1] else 0.0,
    "COMPARE": lambda a: 1.0 if abs(a[0] - a[1]) <= a[2] else 0.0,
}


def wrap32(x):
    """`x` as a 32-bit two's complement integer."""
    return (x + (1 << 31)) % (1 << 32) - (1 << 31)


def trunc_div(a, b):
    return 0 if b == 0 else wrap32(abs(a) // abs(b) * (1 if (a < 0) == (b < 0) else -1))


INTEGER_FOLDS = {
    "ADD": lambda a, b: wrap32(a + b),
    "SUBTRACT": lambda a, b: wrap32(a - b),
    "MULTIPLY": lambda a, b: wrap32(a * b),
    "MULTIPLY_ADD": lambda a, b, c: wrap32(a * b + c),
    "DIVIDE": trunc_div,
    "DIVIDE_FLOOR": lambda a, b: 0 if b == 0 else wrap32(a // b),
    "FLOORED_MODULO": lambda a, b: 0 if b == 0 else a % b,
    "MINIMUM": min,
    "MAXIMUM": max,
    "ABSOLUTE": lambda a: wrap32(abs(a)),
    "SIGN": lambda a: (a > 0) - (a < 0),
}

# Whether this Blender's shader trees take Integer Math (5.3 and later): found once, by adding one. Tests set it.
INTEGER_MATH = None


def integer_math(tree):
    global INTEGER_MATH
    if INTEGER_MATH is None:
        try:
            tree.nodes.remove(tree.nodes.new("FunctionNodeIntegerMath"))
            INTEGER_MATH = True
        except RuntimeError:
            INTEGER_MATH = False
    return INTEGER_MATH


def fold(op, a):
    """The value of Math `op` over constants, or None to leave it to a node."""
    rule = FOLDS.get(op)
    if rule is None:
        return None
    try:
        return rule(a)
    except (OverflowError, ValueError, ZeroDivisionError):
        return None


def build_material(material, doc, base_dir, resolve=None):
    """Replaces `material`'s node tree with the IR document `doc`; returns the warnings. A texture's file is
    `resolve(file)` when given, else joined to `base_dir`."""
    return Builder(material, doc, base_dir, resolve).build()
