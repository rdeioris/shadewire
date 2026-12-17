# Host stubs and implementations as functions

Status: design, 2026-12-16. Not implemented.

## Why

Some nodes cannot be compiled from the material alone: their value depends on the scene. Unreal's
Runtime Virtual Texture Sample is the case at hand. A rock material reads "what the landscape writes into
virtual texture `RVT_Env` at my world XY", and only the renderer knows the landscape. Today the Unreal
lowering encodes that as geomprops named `unreal_rvt_<channel>_<asset>`, one per channel, and the writer side
as extra surface fields `rvt_<channel>`. That is a naming trick:

- a geomprop takes no arguments, so the sample position is fixed to the shading point;
- each channel is a separate read, so a host cannot tell four reads of one texture from four textures;
- nothing in the IR, the reflection or the MaterialX output says "the host must implement this", or which
  document provides it.

MaterialX already has the two pieces needed, and this design uses them as they are:

1. **Stubs.** A `<nodedef>` with no implementation is a node the host must supply. Shadewire compiles a call
   to it as a call to a host function.
2. **Implementations.** A `<nodegraph nodedef="ND_...">` implements a nodedef. Shadewire compiles such an
   implementation as a standalone function with the nodedef's signature, so a host can call it from
   wherever the stub is called: inline, as a callable shader, or to bake it.

A reader document declares the stub; a writer document ships the implementation; the host links calls to
implementations by nodedef name. Shadewire's core gains no virtual texture concept: virtual textures are an
Unreal-lowering convention on top (section 3).

Backward compatibility is not a goal: the geomprop encoding and the `rvt_*` surface fields are removed.

## 1. Stubs

### In MaterialX

```xml
<nodedef name="ND_unreal_vt_RVT_Env" node="unreal_vt_RVT_Env" nodegroup="texture2d">
  <input name="position" type="vector3" value="0, 0, 0" />
  <output name="basecolor" type="color3" value="0, 0, 0" />
  <output name="specular" type="float" value="0" />
  <output name="roughness" type="float" value="0" />
  <output name="normal" type="vector3" value="0, 0, 0" />
</nodedef>

<unreal_vt_RVT_Env name="vt1" type="multioutput">
  <input name="position" type="vector3" nodename="world_position" />
</unreal_vt_RVT_Env>
```

The node is a stub when the document set (the document and its includes) has no implementation of its
nodedef for the target.

### Options

`IrOptions::stubs: Stubs`:

```rust
pub enum Stubs {
    /// A MaterialX node without implementation is an error ("no implementation for ND_..."): the default, so
    /// a typo in a node name never becomes a host call.
    Refuse,
    /// Such a node is a stub call: every one (`None`), or only nodes whose name is listed or matches a listed
    /// prefix ending in `*`.
    Host(Option<Vec<String>>),
}
```

This only governs MaterialX elaboration. Lowerings that create stubs on purpose (Unreal, section 3) create
them whatever the option says.

### In the IR

```rust
/// Dag::stubs: one per distinct nodedef called.
pub struct StubDecl {
    pub name: String,                           // the node name, "unreal_vt_RVT_Env": a valid identifier
    pub inputs: Vec<(String, Type)>,
    pub outputs: Vec<(String, Type, Value)>,    // name, type, default
    pub origin: String,                         // the nodedef, for errors and dumps
}

/// NodeKind::Stub: output `output` of a call to `Dag::stubs[stub]` with `args` (one per input, in order).
Stub { stub: usize, args: Vec<NodeId>, output: usize },
```

- **Pure.** A stub returns the same outputs for the same arguments within one evaluation and has no side
  effects. The optimizer merges identical `Stub` nodes and drops unused ones; it never constant-folds them.
- **One call per argument list.** Backends group `Stub` nodes by `(stub, args)` and emit one call whose
  result feeds every output read: four channels of one virtual texture at one position are one call.
- **Derivatives.** With `host_derivatives`, a stub output's derivative is 0: the host cannot differentiate
  code it has not seen. Reflection flags a texture lookup whose coordinates depend on a stub output
  (`derivative_through_stub`).
- **Node limit.** A call counts as one node towards `max_nodes`.

### Code

Backends with host code (HLSL, GLSL, MSL, WGSL) emit the result struct and a declaration, as they do host
functions today:

```hlsl
struct unreal_vt_RVT_Env_out { float3 basecolor; float specular; float roughness; float3 normal; };
unreal_vt_RVT_Env_out shadewire_stub_unreal_vt_RVT_Env(float3 position);
```

Where a language needs the body in the same module (WGSL, GDShader), the backend follows its host-function
convention. Backends without host code (MDL, the Blender writer, GDShader where it cannot link) replace each
stub output by its default, with a warning.

The MaterialX writer writes the nodedef, without implementation, and the call, so a document round-trips.

### Reflection

`Reflection::stubs`: name, inputs, outputs with defaults. `Contract::host_functions` lists each
`shadewire_stub_<name>` with its parameters and result struct.

## 2. Implementations as functions

### API

```rust
/// The implementation of nodedef `nodedef` (a `<nodegraph nodedef=...>` in `text` or its includes), as a
/// function: its parameters the nodedef's inputs, its fields the nodedef's outputs.
pub fn function_ir(text: &str, location: Option<&str>, nodedef: &str, options: &IrOptions, resolver: &Resolver)
    -> Result<FunctionIr, Error>;

/// The nodedefs `text` implements with nodegraphs: what a host can offer as functions.
pub fn implemented_nodedefs(text: &str, location: Option<&str>, resolver: &Resolver) -> Result<Vec<String>, Error>;
```

`FunctionIr` is a `Dag` whose surface is replaced by the function's outputs, plus the `StubDecl` of its own
signature. Its inputs are `NodeKind::Param(index)` nodes. Inside, everything a material can do is allowed:
textures, uniforms, host context reads (position, normal, texture coordinates). Context reads mean the
context the host sets up for the call (section 3 says what that is for virtual textures); an implementation
that depends only on its inputs needs none.

### Code

Each backend with host code compiles a `FunctionIr` to:

```hlsl
struct unreal_vt_RVT_Env_out { ... };                          // the same struct as the stub's
unreal_vt_RVT_Env_out shadewire_fn_unreal_vt_RVT_Env(float3 position) { ... }
```

The struct name and layout come from the nodedef, so a stub and an implementation of the same nodedef agree
by construction: a host can define `shadewire_stub_X` as `return shadewire_fn_X(...)`, or route the call
anywhere else. A function compiles alone (its own textures, uniforms and host functions, listed in its
reflection) or alongside a material.

The MaterialX writer writes a `FunctionIr` back as the nodedef plus its `<nodegraph nodedef=...>`.

### Signatures

A stub call and an implementation are linked by nodedef name. If two documents declare the same nodedef with
different inputs or outputs, the host must refuse the link; `StubDecl` equality is the check.

## 3. Virtual textures as an Unreal convention

### The nodedef

Asset `A` with material type `T` is the nodedef `ND_unreal_vt_<A>`, node `unreal_vt_<A>`. `A` is named
after the asset's package path, so two assets of one name in different folders (each lowered with its own
material, in its own document, where no lowering could see the clash) are different stubs:

- the mount point `/Game/` is dropped; another mount (a plugin's content, `/MyPlugin/...`) is kept as the
  first component;
- the object name (after the `.`) follows, unless it repeats the package's last component;
- the separators become `_`, then anything but letters, digits and `_` becomes `_`, runs of `_` collapse to
  one, leading and trailing `_` are dropped, and an empty name is `unnamed`.

`/Game/Env/RVT_Env.RVT_Env` is `Env_RVT_Env`, `/MyPlugin/RVT/RVT_Height.RVT_Height` is
`MyPlugin_RVT_RVT_Height`. A bare name with no path (older graph dumps) is its object name, sanitised the same
way. Readers and writers name it alike (`virtual_texture_name`).

- input `position`: vector3, Unreal world space in centimetres. Meaning: "the virtual texture at this
  point's XY".
- outputs: the channels `T` stores, in lower case, with Unreal's types: `basecolor` color3, `specular` float,
  `roughness` float, `normal` vector3 (unpacked, world space), `worldheight` float (centimetres), `mask`
  float, `displacement` float, `mask4` vector4. Defaults 0, which is what Unreal gives where no volume covers
  the point.

### Readers

The Unreal lowering turns `RuntimeVirtualTextureSample(Parameter)` of `A` into a call of `unreal_vt_<A>`:
`position` is the sample's `WorldPosition` input when linked, else the shading point's absolute world
position. A material that both writes and samples a virtual texture keeps today's self-read rule (the sample
reads back what its own output node writes).

### Writers

Which virtual textures a material writes is not a property of the material in Unreal but of each primitive
("Draw in Virtual Textures"). So the lowering is told:

```rust
pub struct VirtualTextureWrite { pub asset: String, pub material_type: String }
pub struct WriterContext {
    pub writes: Vec<VirtualTextureWrite>,
    /// The landscape's world transform, for a landscape material: texture coordinate 0 (landscape
    /// coordinates) becomes a function of `position`.
    pub landscape: Option<LandscapeTransform>,   // location (cm), quad size (cm), as LandscapeLayers knows it
}
pub fn to_ir_with(text, material, options, extras, writer: Option<&WriterContext>) -> Result<MaterialIr, Error>;
```

For each write, the lowering builds a `FunctionIr` implementing `ND_unreal_vt_<A>` from the material's
Runtime Virtual Texture Output inputs, restricted to the channels `T` stores, evaluated at `position`:

- the writer's world position reads become `position`;
- with `landscape`, texture coordinate 0 becomes `(position.xy - location.xy) / quad_size` with the
  landscape's v orientation, so the layer images and tiled textures need no host coordinates;
- `worldheight`, when `T` stores it, is `position.z` unless the output node writes one;
- the normal stays a host context read: the host supplies the writer surface's normal at the call.

`MaterialIr::functions` carries them; the MaterialX writer writes each as the nodedef and its nodegraph into
the material's document. `Extras::virtual_texture_output`, the geomprop helpers
(`virtual_texture_geomprop`, `parse_virtual_texture_geomprop`, `VIRTUAL_TEXTURE_PREFIX`) and the `rvt_*`
extra surface fields are removed.

### What a host does

A host that implements `unreal_vt_<A>`:

1. finds the document implementing `ND_unreal_vt_<A>` among the scene's materials, and the geometry those
   materials are bound to (the writers);
2. at a call, replaces `position`'s z by the writer surface's height at its XY, sets the context normal to
   the surface normal there, and calls `shadewire_fn_unreal_vt_<A>`;
3. without an implementation, or off the writers, returns the defaults.

## 4. The export (Unreal plugin)

- Readers: the nodedefs and calls, from the lowering.
- Writers: for each primitive drawing into virtual textures used by a Runtime Virtual Texture Volume in the
  level, the lowering gets the primitive's list (asset, material type) and, for a landscape, its transform;
  the material's document gets one implementation per virtual texture. A material used by primitives with
  different lists is written once per list, as separate documents (`<Material>_vt<N>.mtlx`), each bound to
  its primitives. A primitive drawing into no virtual texture gets the material without implementations.
- Nothing is added to the USD stage: the material bindings are the link.

## 5. A landscape as USD, one mesh per component

Unreal's USD exporter writes a landscape as one mesh with one baked UsdPreviewSurface: its components, the
materials they override and their paint layers are gone, so a host cannot tell which document writes where,
nor answer the documents' `landscape_layer_<name>` geomprops. The plugin writes it instead:

```cpp
UFUNCTION(BlueprintCallable, Category = "Shadewire")
static bool ExportLandscapeUsd(ALandscapeProxy* Landscape, const FString& FilePath, int32 Lod = 0);
```

`FilePath` is a USD layer (`.usda` or `.usdc`), Z up, metres per unit 0.01, in the coordinates Unreal's USD
exporter gives the rest of the level (its `UnrealToUsd` conversion), so the layer can stand in for the
exporter's own landscape prim. It holds:

- `/<Landscape>`: an Xform, the default prim, without a transform (points are in stage space).
- `/<Landscape>/<Component>`: one Mesh per landscape component, from its height data at `Lod` (0: every
  vertex): its vertices on the component's grid, two triangles per quad split as Unreal splits them,
  normals, `primvars:st` (landscape coordinates, as texture coordinate 0 reads them) and, for each paint
  layer the component has, `primvars:landscape_layer_<name>` (float, vertex interpolation, the layer's
  weight 0–1, named as the lowering names the geomprop). A layer the component has not painted is not
  written (the geomprop reads 0). Faces whose vertices the visibility layer hides are left out.
- The component's material, its override if it has one, else the landscape's, lowered with the
  component's virtual texture writes and the landscape's transform (section 3, Writers), written as the
  USD material exporter writes a material: `<Document>.mtlx` and `<Document>.usdc` beside the layer, the
  textures in a `Textures` folder, the Material bound to the component's mesh. `<Document>` is named as the
  level export names it (`<Material>` for no writes, `<Material>_vt<N>` per distinct write list), so
  components with the same material and list share one document.

The commandlet gets `-landscape=<actor>` with `-level=` to call it for one landscape actor of the level.

What a static mesh writes is still not in a USD export: the USD material exporter sees materials, not the
primitives they are drawn by.

## Tests

- MaterialX: a nodedef without implementation is refused by default and is a `Stub` node under
  `Stubs::Host`; a listed prefix accepts only matching names.
- Optimizer: two reads of different outputs of one stub at one position are one call; an unused call is
  dropped; a call is never constant-folded.
- Backends with host code: a material calling a stub declares `shadewire_stub_<name>` once and compiles with
  a host body (DXC, glslang, naga); backends without host code give the defaults and warn.
- Functions: `function_ir` of a nodegraph implementation compiles to `shadewire_fn_<name>`; a host body
  `return shadewire_fn_X(position);` for the stub compiles and gives the same values as inlining the
  nodegraph; mismatched declarations of one nodedef are detected.
- Unreal readers: a virtual texture sample is one stub call with the stored channels; a linked
  `WorldPosition` is the argument.
- Unreal writers: a landscape material writing two virtual textures (colour and height types) gives two
  functions with the stored channels; texture coordinate 0 inside is a function of `position`; the written
  MaterialX validates with MaterialX's own validator and round-trips.
- Landscape USD (in the editor, by hand): a small landscape with two paint layers and one component
  overriding its material exports one mesh per component, each with the painted layers' primvars, bound to
  two documents; the layer opens in usdview over the level export without seams or offsets.
