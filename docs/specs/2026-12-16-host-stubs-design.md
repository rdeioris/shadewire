# Host stubs and entry points

Status: design, 2026-12-16. Not implemented.

## Why

Some nodes cannot be compiled from the material alone: their value depends on the scene. Unreal's
Runtime Virtual Texture Sample is the case at hand. A rock material reads "what the landscape writes into
virtual texture `RVT_Env` at my world XY", and only the renderer knows the landscape. Today the Unreal
lowering encodes that as geomprops named `unreal_rvt_<channel>_<asset>`, one per channel, and the writer side
as extra surface fields `rvt_<channel>`. That works, but it is a naming trick:

- a geomprop takes no arguments, so the sample position is fixed to the shading point;
- each channel is a separate read, so a host that answers with one expensive evaluation per sample cannot
  tell four reads of one texture apart from four textures;
- nothing in the IR, the reflection or the MaterialX output says "the host must implement this".

This design adds two generic features and rebuilds virtual textures on them as an Unreal convention:

1. **Stubs**: nodes whose implementation the host supplies. The IR calls them with arguments and gets one
   or more outputs back; backends declare them and leave the body to the host.
2. **Entry points**: named sets of a material's outputs, compiled as functions of their own beside
   `shadewire_eval_surface()`, so a host can evaluate part of a material elsewhere (a callable shader, a bake,
   another pass).

Neither knows about virtual textures. Shadewire's core gains no virtual texture concept.

## 1. Stubs

### In MaterialX

A stub is a `<nodedef>` with no implementation for the target: no `nodegraph`, no `<implementation>`.
Inputs and outputs are declared as usual, with types and default values:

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

Today such a node is an error ("no implementation for ND_..."), and by default it stays one: a typo in a
node name must not silently become a call into the host.

### Options

`IrOptions` gains:

```rust
pub enum Stubs {
    /// A node without implementation is an error (today's behaviour; the default).
    Refuse,
    /// Each output of such a node is its nodedef default, with a warning. For hosts that cannot take host code
    /// (MDL, Blender, Godot).
    Defaults,
    /// Such a node is a stub call the host implements: every one (`only: None`), or only nodes whose name is
    /// listed or matches a listed prefix ending in `*` (`only: Some(["unreal_vt_*"])`); others are refused.
    Host { only: Option<Vec<String>> },
}
pub stubs: Stubs,
```

### In the IR

```rust
/// Dag::stubs: one per distinct stub node definition the material calls.
pub struct StubDecl {
    pub name: String,                           // "unreal_vt_RVT_Env", a valid identifier
    pub inputs: Vec<(String, Type)>,
    pub outputs: Vec<(String, Type, Value)>,    // name, type, default
    pub origin: String,                         // the nodedef, for errors and dumps
}

/// NodeKind::Stub: output `output` of a call to `Dag::stubs[stub]` with `args` (one per input, in order).
Stub { stub: usize, args: Vec<NodeId>, output: usize },
```

Rules:

- **Pure.** A stub is assumed to have no side effects and to return the same outputs for the same arguments
  within one evaluation. The optimizer merges identical `Stub` nodes and drops unused ones; it never folds
  them to constants.
- **One call per argument list.** Backends group `Stub` nodes by `(stub, args)` and emit one call whose
  result struct feeds every output read. Four channels of one virtual texture at one position are one call.
- **Derivatives.** With `host_derivatives`, the derivative of a stub output is 0 (documented; the host
  cannot differentiate code it has not seen). A texture lookup whose coordinates depend on a stub output
  therefore samples at the footprint of its other terms. Reflection flags it (`derivative_through_stub`) so a
  host can warn. Hosts with implicit derivatives (fragment shaders) are unaffected.
- **Node limit.** A stub call counts as one node towards `max_nodes`.

### Code

Each backend emits, the same way it emits host functions today:

```hlsl
struct unreal_vt_RVT_Env_out { float3 basecolor; float specular; float roughness; float3 normal; };
unreal_vt_RVT_Env_out shadewire_stub_unreal_vt_RVT_Env(float3 position);
```

and calls it once per `(stub, args)`. Where a language needs a body in the same module (WGSL, GDShader),
the backend follows its existing host-function convention. MDL and the Blender writer have no host code:
they compile with `Stubs::Defaults`; asked for `Stubs::Host` they fail with `Error::NoTranslation`.

The MaterialX writer writes the stub's `<nodedef>` (without implementation) and the call node, so a material
round-trips.

### Reflection

`Reflection::stubs`: each stub's name, inputs, outputs with defaults, and the entry points that call it.
`Contract::host_functions` lists `shadewire_stub_<name>` with its parameters and its result struct, so a host
can generate or check its definitions. The existing `shadewire_host_*` reads (position, normal, texture
coordinates, geomprops) are, in effect, stubs without arguments; they stay as they are.

## 2. Entry points

A host asks for one or more named sets of outputs of the material's nodegraph(s):

```rust
pub struct EntryRequest { pub name: String, pub outputs: Vec<String> }
pub entries: Vec<EntryRequest>,   // IrOptions
```

An output name refers to an `<output>` of a nodegraph the material's shader reads from (the same graph, as
the MaterialX writer emits them). A requested output that does not exist is an error; an entry whose outputs
all exist but none is connected to anything evaluates to its outputs' defaults.

In the IR: `Dag::entries: Vec<Entry { name, fields: Vec<SurfaceField> }>`, optimized together with the
surface (shared nodes stay shared within one compile). Each backend emits, beside `shadewire_eval_surface()`:

```hlsl
struct Entry_unreal_vt { float3 rvt_basecolor; float rvt_specular; float rvt_roughness; float3 rvt_normal; float rvt_worldheight; };
Entry_unreal_vt shadewire_eval_unreal_vt();
```

Reflection lists each entry with its fields and the host functions and stubs it calls (as `Coverage` does
for the opacity entry today), so a host can compile an entry alone and define only what it needs. The
opacity and coverage entry points are a precedent and are not changed.

## 3. Virtual textures as an Unreal convention

### Readers

The Unreal lowering turns `RuntimeVirtualTextureSample(Parameter)` of asset `A` (object name sanitised to an
identifier, as `virtual_texture_geomprop` does today) with material type `T` into a call to stub
`unreal_vt_<A>`:

- input `position`: vector3, Unreal world space in centimetres: the sample's `WorldPosition` input when
  linked, else the shading point's absolute world position;
- outputs: the channels `T` stores (`stored_channels`), named in lower case, with Unreal's types: `basecolor`
  color3, `specular` float, `roughness` float, `normal` vector3 (unpacked, world space), `worldheight` float
  (centimetres), `mask` float, `displacement` float, `mask4` vector4. Defaults 0, as today.

When `IrOptions::stubs` does not accept `unreal_vt_*`, the lowering keeps today's geomprops, so existing
hosts see no change. A material that both writes and reads a virtual texture keeps today's self-read rule.

### Writers

`Extras::virtual_texture_output` produces the entry point `unreal_vt` with fields `rvt_<channel>` (the
names the MaterialX writer already uses), instead of extra surface fields. The MaterialX writer writes them
as nodegraph outputs, as now.

Which virtual texture a writer draws into is not a property of the material: in Unreal it is the primitive's
"Draw in Virtual Textures" list. So it is not in the material either; see the export.

### What a host does

A host that implements `unreal_vt_<A>`:

1. finds the writers of `A` from the scene (see the export);
2. at a call, finds the writer surface under `position`'s XY (its height there) and evaluates the writer
   material's `unreal_vt` entry at that point, or reads a baked image of it;
3. returns the channels the call's outputs name.

A host that does not returns the defaults, 0, which is what Unreal gives where no volume covers the point.

## 4. The export (Unreal plugin)

### Materials

Readers get the stub nodedefs and calls (section 3). Writers get their `rvt_*` outputs, as now.

### Scene marks (USD)

- On every primitive that draws into virtual textures: `token[] unreal:virtualTextures`, the asset names
  (sanitised as above), from its "Draw in Virtual Textures" list. Assets that no Runtime Virtual Texture
  Volume in the level uses are left out.
- One prim per virtual texture used, under `/<root>/VirtualTextures/<A>`, from its volume:
  - `token unreal:materialType` (`BaseColor_Normal_Specular`, `WorldHeight`, ...);
  - `float3[] extent`: the volume's world box (two corners, in the stage's units and axes);
  - `asset unreal:heights`: a 16-bit greyscale PNG of the writers' top surface over the box, heights mapped
    linearly to the box's z range, 0 where no writer covers a texel; texel size the landscape's quad size,
    or 1 m without a landscape. This is what a host needs to find the writer surface under a point, and it is
    the full content of a `WorldHeight` virtual texture.

The landscape is the only writer most levels have; the format does not assume it.

## Compatibility

- Default options change nothing: `Stubs::Refuse`, no entries, Unreal virtual texture reads stay geomprops.
- `to_ir_with` and `Extras` keep their signatures. With `Extras::virtual_texture_output` the `rvt_*` values
  move from extra surface fields to the `unreal_vt` entry; hosts reading them as surface fields need the
  entry instead. This is the one breaking change, and it ships with a CHANGELOG entry.
- The C API gains `stubs` and `entries` in its options, and stub/entry lists in reflection.

## Tests

- MaterialX: a nodedef without implementation is refused by default, gives defaults with a warning under
  `Defaults`, and is a `Stub` node under `Host`; `only` refuses unlisted names.
- Optimizer: two reads of different outputs of one stub at one position are one call; an unused stub call
  is dropped; a stub is never constant-folded.
- Each backend with host code (HLSL, GLSL, MSL, WGSL): a material calling a stub compiles and declares
  `shadewire_stub_<name>` once; the shader compiles with a host body supplied (DXC, glslang, naga).
- Entry points: an entry over a nodegraph's extra outputs gives the same values as making those outputs
  the surface's fields; reflection lists its host functions.
- Unreal: a virtual texture sample becomes one stub call with the stored channels; `WorldPosition` is the
  argument when linked; the writer's outputs become the `unreal_vt` entry; the MaterialX output validates and
  round-trips.
- Export: a level whose landscape draws into two virtual textures writes `unreal:virtualTextures` with both names on it,
  two volume prims with the volumes' boxes, and their height images.
