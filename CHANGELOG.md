# Changelog

## Unreleased

- **Host stubs carry textures, derivatives and code; Unreal Custom expressions are stubs.** `StubDecl` gains
  `textures` (texture inputs: the call passes each as a texture and its sampler, after the value inputs, and
  `NodeKind::Stub::textures` gives the `Dag::textures` each call reads), `derivatives` (in code compiled with host
  derivatives the call also passes the differentiable inputs' derivatives, `<input>_dx` then `<input>_dy`, and the
  result struct carries `<output>_dx` and `<output>_dy`) and `code` (`StubCode`: source for a host target). In
  MaterialX a texture input is a `filename` input with `<name>_uaddressmode`, `<name>_vaddressmode` and
  `<name>_filtertype` string inputs, `derivatives="true"` is on the nodedef, and the code is an
  `<implementation nodedef=... target=... sourcecode=...>`; a nodedef with such an implementation is a stub call
  whatever `IrOptions::stubs` says. A Custom expression lowers to the stub `ND_unreal_custom_<hash>` (FNV-1a of its
  defines, code, inputs and outputs): an input per value input, typed by what is linked, a texture input per
  texture object, outputs `out` then the additional outputs (all defaulting to 0), derivatives, and the code
  (target `unreal_hlsl`) after its `#define`s. Material attributes outputs and include files keep the 0 fallback.
  PixelDepth is the stub `ND_unreal_pixel_depth` (one float `out`, Unreal's centimetres, defaulting to 1).

- **Unreal: runtime virtual textures as stubs and functions.** A Runtime Virtual Texture Sample of asset `A` is a
  call of the host stub `ND_unreal_vt_<A>`: input `position` (the sample's WorldPosition, else the shading point,
  in Unreal's centimetres), an output per channel the texture's material type stores, in lower case, defaulting to
  0. `<A>` is the asset's package path without the `/Game/` mount point (a plugin's mount kept), and its object name
  unless that repeats the package's last component, separators made `_` (`/Game/Env/RVT_Env.RVT_Env` is
  `ND_unreal_vt_Env_RVT_Env`), so two assets of one name in different folders do not share a stub; a bare name is
  its object name (`virtual_texture_name`). A writer gets its implementations: `shadewire_unreal::to_ir_with` and `to_ir_with_layers` take
  `Option<&WriterContext>` (the `VirtualTextureWrite`s, asset and material type, the primitives draw the material
  into, and a `LandscapeTransform`), and `MaterialIr::functions` has one function per texture from the material's
  Runtime Virtual Texture Output at `position`, texture coordinate 0 placed by the landscape's transform,
  `worldheight` `position.z` when unwritten, the normal a host read. `shadewire_mtlx::from_ir_with_functions`
  writes a material and its functions as one document; C's `shadewire_unreal_to_ir_with` takes
  `shadewire_unreal_vt_write`s and a `shadewire_unreal_landscape`, `shadewire_ir_function_count` and
  `shadewire_ir_function` read the functions and `shadewire_ir_to_mtlx` writes them; Python's `unreal.to_ir` takes
  `writes=` and `landscape=` and `Ir.functions` lists them. The Unreal plugin's commandlet exports a level with
  `-level=`: each material once per list of virtual textures its primitives draw it into (`<Material>_vt<N>`), with
  `bindings.json`. Removed, with no replacement: the `unreal_rvt_<channel>_<asset>` geomprops
  (`virtual_texture_geomprop`, `parse_virtual_texture_geomprop`, `VIRTUAL_TEXTURE_PREFIX`), the `rvt_*` surface
  fields, `Extras::virtual_texture_output` and C's `SHADEWIRE_UNREAL_VIRTUAL_TEXTURE_OUTPUT`.
- **Functions.** A nodedef's nodegraph implementation compiles as a function a host can call from the stub's body:
  `shadewire_mtlx::function_ir` (C's `shadewire_mtlx_function_ir`, Python's `shadewire.mtlx.function_ir`) lowers
  `<nodegraph nodedef=...>` to a `FunctionIr` of model `function`, its signature the stub's `StubDecl` in
  `Dag::signature` and each nodedef input a `NodeKind::Param`; `implemented_nodedefs` lists what a document
  implements. WGSL, GLSL, HLSL and MSL compile it to `shadewire_fn_<node>(inputs) -> <node>_out`, alone or, with
  `compile_with_functions` (C's `shadewire_compile_with_functions`, Python's `functions=`), into a material's module
  and its opacity module, with its resources named after it and bound after the material's. Its reflection has
  `function` and `contract.function` in place of `contract.entry_points`; `Compiled::functions` (C's
  `shadewire_compiled_function_reflection_json`, Python's `Compiled.functions`) has those of the functions compiled
  beside a material. The MaterialX writer writes a function as its nodedef and nodegraph; the IR JSON has a
  `signature` and `param` nodes; MDL and Godot refuse functions. The contract stays at version 1:
  `entry_points` is only absent for a function.
- **Host stubs.** A MaterialX node whose nodedef has no implementation can compile as a call of a function the host
  defines, instead of failing with "no implementation for ND_...": `IrOptions::stubs` is `Stubs::Refuse` (the
  default) or `Stubs::Host`, for every such node or only the node names listed (a name ending in `*` a prefix);
  Python's `shadewire.mtlx.to_ir(stubs=True | [names])`, C's `stubs`, `stub_names` and `stub_name_count` in
  `shadewire_mtlx_options`. In the IR the nodedef is a `StubDecl` in `Dag::stubs` (inputs, outputs with their
  defaults) and each output read a `NodeKind::Stub` node; the optimizer merges equal reads and drops unused ones but
  never folds one. WGSL, GLSL, HLSL and MSL declare the struct `<node>_out` and `shadewire_stub_<node>(inputs)` (WGSL
  leaves the function to the host's module, as its host functions) and make one call per argument list, the opacity
  and coverage entry points included. MDL, Godot, the Blender builder and Bevy read the outputs' defaults, the first
  three with a note. `reflection.stubs` lists them, `contract.host_functions` has each function with a struct
  `returns` (`HostReturn`), a field's `depends.stubs` the stubs it reads, and a texture looked up at coordinates
  that depend on a stub output is `derivative_through_stub` (with host derivatives a stub output's derivative is 0).
  The MaterialX writer writes the nodedef without implementation and the call; a nodedef output's `default` (or
  `value`) is its default. The IR JSON has `stub` nodes and a `stubs` table.
- **Host contract.** The reflection has a `contract`: a `version` (1; a host refuses one it does not know), the
  model and its struct's fields in order, the entry points, and every `shadewire_host_*` function the code calls
  with its signature. For renderers that splice the code into their own shader. See README, Host contract.
- **`shadewire_eval_opacity()`.** Next to `shadewire_eval_surface()` in WGSL, GLSL, HLSL and MSL: the model's
  opacity alone, from the material's nodes cut to what it reads and optimized again. `contract.opacity` says
  whether it is opaque, a constant, uniform or varying, and which host functions it calls. `Compiled::opacity_code`
  (the CLI's `--opacity-output`, C's `shadewire_compiled_opacity_code`) is a module of the opacity entry points alone, for depth, pick and shadow passes.
- **`shadewire_eval_coverage()`.** The coverage a hashed (dithered) transparency should draw the material with: the
  opacity less what transmission lets through, `1 − transmission × (1 − metalness) × luminance(tint) × (1 − F0)`, so
  clear glass reads as mostly see-through. An approximation; `contract.coverage` and `contract.transmission`
  describe it.
- **MDL: in-memory modules.** `Resolver::in_memory` (and the `modules` member) serves imported modules by
  absolute name from memory, after the search path and before the vendored modules, for hosts without a file system.
- **Python: `Compiled.opacity_code`.** The opacity module, as in Rust and C.
- **`shadewire-wasm`.** The compiler as WebAssembly (wasm-bindgen) for a page to import lazily: MaterialX, Blender
  graph or MDL text in, WGSL, the opacity module and the reflection out. About 4.0 MB, 850 KB gzipped. Not published.
- **Distill: the tangent follows the rougher direction.** open_pbr_surface stretches an anisotropic lobe along
  `geometry_tangent`; where a lobe is rougher along v than u, the distilled `geometry_tangent` (and
  `geometry_coat_tangent` for a coat) is now the lobe's tangent turned about its normal. It stayed u, stretching
  the lobe the wrong way.
- **MDL: a microfacet lobe's `roughness_u` runs across `tangent_u`.** As the MDL SDK distiller's `ue4` target and
  RTX's real-time renderer have it: vMaterials' brushed metals (`roughness_u` from `brush_width`, the larger) smear
  along v, as RTX shows them. The lobe's roughness pair is (`roughness_v`, `roughness_u`) along its tangent.
- **Distill: `distill_weighted_grazing`.** A new `IrOptions` flag for hosts whose Fresnel scales its grazing
  reflectance by `specular_weight` as well: a weighted dielectric reflection layer under a metal (OmniPBR's
  `specular_level`, a `custom_curve_layer` whose weight scales its whole curve) puts its weight in `specular_weight`,
  blended to one by `base_metalness`, instead of folding it into `specular_ior`. Off by default, where
  `open_pbr_surface`'s own reading of `specular_weight` holds.
- **Blender: MDL flakes and hashes.** Car paints and other flake materials imported from MDL had no flakes: their
  integer hashes run through `^`, which Blender's shader nodes lack, and read as zero. `IrOptions::hashes_as_noise`
  (`shadewire.mdl.to_ir(hashes_as_noise=True)`, `shadewire ir --hashes-as-noise`), which the add-on sets for MDL,
  reads vMaterials' `flake_noise` as Worley noise (the nearest jittered cell's distance and random numbers, one
  Voronoi texture each in Blender, where the original's 27 hashed cells built a tree Blender took over half an hour
  on) and draws every other integer hash from cell noise (`shadewire::optimize::hashes`): random as the original,
  not its numbers, and the same for a cell wherever it is hashed. The vMaterials flake materials build in seconds
  with their flakes. The builder reads a Worley noise's cell style as Voronoi's color, and moves the coordinate so
  Voronoi's corner-based randomness jitters points about the cell centre as MaterialX's does.
- **MDL: an invalid texture is 0 texels.** `tex::width`, `tex::height` and `tex::depth` of an invalid texture
  (`texture_2d()`, an empty file) are 0, as the MDL spec has them; they were 1024. `base.mdl`'s lookups test the size,
  so an empty normal map (`base::tangent_space_normal_texture(texture_2d())`, as Kit's glass templates pass one) bent
  the normal by a lookup of a missing texture instead of keeping the shading normal.

## 0.4.0 (2026-11-13)

- **Blender: MDL import and export.** File > Import > MDL (Shadewire) creates one Blender material per exported
  material of a module: in Principled BSDF mode distilled to one Principled BSDF (`open_pbr_surface`), in MDL Lobes
  mode as its lobes. Search paths come from the import dialog and the add-on's preferences, and Rebuild uses the ones
  a material was built with; Fill Materials and Rebuild (now "Rebuild from Source") read `.mdl` as well as `.mtlx`.
  File > Export > MDL (Shadewire) writes each material as an MDL 1.7 module (one material: the chosen file; several:
  one module each beside it, named after the material), its textures copied into `textures/` and referenced as
  `./textures/...`; what MDL cannot say is reported as warnings. `blender/test_mdl.py` tests both.
- **MDL: `::name` is the module scope's `name`.** A rooted name with no module before it (vMaterials'
  `::perlin_noise_bump_texture(...)` calling the module's own function) resolved as a module path and failed with
  "unknown function"; it now looks up the module's declarations and `using` imports, as the MDL SDK does.
- **Blender: the empty closure.** The builder handles the IR's `empty` closure (a mix side or layer top that scatters
  nothing): materials whose lobes held one failed to build with `KeyError: 'empty'`.
- **Tables read at a run-time index.** `NodeKind::Lookup { table, index }` reads `Dag::tables[table]` (a
  constant array of scalars or vectors, `Table`) at an integer node, clamped to the table: the interpreter and the
  optimizer (a constant index folds) evaluate it, every back end writes the table once (WGSL `var<private>`, GLSL
  an array constructor, HLSL `static const`, MSL `constant`, Godot and MDL `const`), and the IR document lists
  `tables` and `lookup` nodes. The MDL reader makes one for an array of more than 64 known elements indexed at run
  time, which it refused before (vMaterials' `Aluminum_Anodized` carries its own 4D Perlin noise and its tables);
  the Blender add-on builds it as an N x 1 float image. The MaterialX writer refuses a lookup.
- **Blender 5.3.** The add-on finds out once whether shader trees take the Integer Math node (Blender 5.3) and
  then builds every integer op on it: exact 32-bit two's complement, multiplies wrapping, a float truncated toward
  zero, as the IR computes, where float math lost everything past 24 bits; masks of `2^k - 1` and shifts by a
  constant are exact over the 32 bits. The Principled BSDF's new transmission dispersion inputs map to OpenPBR's
  `transmission_dispersion_scale` and `transmission_dispersion_abbe_number` on import and export
  (standard_surface's `transmission_dispersion`, an Abbe number, as a scale of 1 and that number). Earlier Blenders
  are unchanged. `test_graph.py` compares its fixtures only in the Blender version that made them.
- **Blender: integer bit ops.** `bitwise_and` with a constant `2^k - 1` mask, `shift_left`, `shift_right` and
  `shift_right_unsigned` by a constant build as float math (a floored modulo, a multiply, a floor division), exact
  within a float's 24 bits; they read as zero before. A run-time mask, `bitwise_or` and `bitwise_xor` still do,
  with a warning.
- **Blender: MDL materials of USD scenes.** The USD import hook claims materials whose `mdl` surface comes from an
  MDL module (`info:mdl:sourceAsset` and its `subIdentifier`, as Omniverse writes them) when they have no MaterialX
  surface, and builds them with the shader's authored inputs as the material's arguments, textures imported through
  the importer. The module is found through USD's resolver, else on the add-on's MDL search paths.
- **MDL arguments in Python and the CLI.** `shadewire.mdl.to_ir(..., arguments=[(name, value)])` and
  `--mdl-args FILE` replace parameter defaults with typed arguments (`shadewire_mdl::to_ir_with_args`).
- **Python: `distill`.** `shadewire.mtlx.to_ir` and `shadewire.mdl.to_ir` take `distill=True`, as the CLI's
  `--distill`: a material that would open into a closure tree comes out as an `open_pbr_surface` when `models`
  accepts it.
- **Unreal Engine materials.** `shadewire-unreal` reads the `shadewire-unreal-graph` JSON an Unreal editor plugin
  (`unreal/Shadewire`, built against UE 5.8) dumps from materials and material instances: legacy shading models
  become `open_pbr_surface` (Unlit `surface_unlit`), parameters uniforms, instance chains apply their overrides,
  material functions inline, reroutes, masks and static and engine switches are followed as Unreal follows them.
  The plugin exports MaterialX and MDL from the Content Browser and from a commandlet, through the C library.
- **Unreal Substrate.** A Substrate material's Front Material becomes a closure tree: slabs as specular over
  diffuse or subsurface with haze and fuzz, simple clear coat, unlit, and horizontal mixing, vertical layering, add,
  weight and select as `mix`, `layer`, `add` and `multiply`; Substrate's helper nodes compute what Unreal's shaders
  do. The plugin's MaterialX export accepts closure trees beside `open_pbr_surface`.
- **Unreal USD export with MaterialX.** With the plugin enabled, Unreal's USD level export writes each material it
  bakes as a Shadewire MaterialX document and a USD layer referencing it, through exporters the engine picks for
  `UMaterial` and `UMaterialInstance`; meshes keep their binding and skeletal meshes their UsdSkel rig. A packaged
  plugin now carries the C library in its `Binaries` folder.
- **MaterialX writer:** a value a front end made at a compound's own origin is no longer taken for part of the
  compound (it was left unwritten while something else read it).
- **CLI:** Unreal graphs wherever a Blender graph is read (`--format unreal`); a `.json` input is told apart by its
  `format`. **Python:** `shadewire.unreal` (`to_ir`, `material_names`). **C:** `shadewire_unreal_to_ir`,
  `shadewire_unreal_material_names`.
- **MDL:** a relative texture path is written as a strict relative path (`./textures/a.png`; MDL 1.6 dropped weak
  relative paths) and read back without the `./`.
- **Host derivatives.** `CompileOptions::host_derivatives` (and `MaterialOptions::host_derivatives`): the code
  carries the screen-space derivatives of every node a texture coordinate depends on through the graph by the chain
  rule, from the host's derivatives of the context reads (`shadewire_host_<read>_dx` / `_dy`, listed in the new
  `context.derivatives`), samples with `textureSampleGrad` and answers `dpdx` / `dpdy` with the carried values. For
  hosts whose pixels need not share a triangle with their 2 × 2 quad, as a visibility buffer's full-screen shading,
  where the hardware's derivatives cross triangles and read the wrong mip at outlines and UV seams. Each op has a
  rule beside its code (`shader::material::derivative`); noise, colour-space changes, normal maps, hex tiling and the
  piecewise-constant ops carry zero, as does a texture's colour used as another's coordinates. A point transform's
  derivative moves by the matching vector transform, which reflection then lists too. Off by default; the C API is
  unchanged. Tested against finite differences of the interpreter on the GPU (`gpu_derivatives`, opt-in like the
  parity test).
- **Per-field dependencies in reflection.** Each entry of `params` has `depends`: the uniforms (by name), textures
  (by `textures[].index`), varyings, derived reads (`view_direction_*`), globals (`time`, `frame`), geomprops and
  space transforms its value reaches in the compiled graph, each list sorted (`shadewire::FieldDepends`). All lists
  empty means constant. A host can tell, say, that only roughness samples a texture, or that emission is animated,
  without reading the whole material's `context`. It is in the reflection JSON, so C and Python get it unchanged.
- **C: a reusable MDL modules handle.** `shadewire_mdl_modules` wraps `shadewire_mdl::Modules`: made once with a
  search path (`shadewire_mdl_modules_new` with `shadewire_mdl_modules_options`, versioned by `struct_size`), it
  lowers any number of materials (`shadewire_mdl_modules_to_ir`, a `.mdl` path or a module name, typed
  `shadewire_mdl_arg`s with `arg_size`) and lists them (`_material_names`), parsing each module and its imports once.
  A stage's materials then share the parsed `::base`, `::OmniPBR` and the rest instead of re-reading them on every
  call (Omniverse materials: about 195 ms per call down to about 7 ms). The handle may be used from several threads at
  once; free it with `shadewire_mdl_modules_free`.
- **Integer bitwise ops.** `Op::BitwiseAnd`, `BitwiseOr`, `BitwiseXor`, `ShiftLeft`, `ShiftRight` (arithmetic) and
  `ShiftRightUnsigned`, on two's-complement integers with shift amounts taken modulo 32 (IR names `bitwise_and` ..
  `shift_right_unsigned`; MaterialX `shadewire_*` nodedefs in `shadewire_ir.mtlx`). The MDL front end lowers run-time
  `&`, `|`, `^`, `<<`, `>>` and `>>>` to them, where it rejected them before; a constant shift or low mask is no longer
  rewritten as float arithmetic, which rounded past 2^24. A `Multiply` of integers now wraps in i32, and MDL's integer
  `*` lowers to it rather than to a floored float product, so hashes such as `(i ^ seed) * 1075385539` keep their
  low bits. The MaterialX writer still writes an integer multiply as a float one.
- **MDL: a module under nested search path roots answers to each name.** A file under two roots, one inside the
  other (Kit's `core` and `core/Base`), is reachable as `::Base::OmniPBR` and `::OmniPBR` whichever name loaded it
  first, so materials sharing a `Modules` no longer depend on load order.

## 0.3.0 (2026-10-19)

Since 0.2.0.

### Highlights

- **NVIDIA MDL, both ways.** `shadewire-mdl` reads MDL modules (1.0 to 1.11) with a compile-time evaluator: the
  chosen material runs symbolically, known values fold, varying ones become IR nodes, calls inline, run-time branches
  are predicated and loops unroll. The standard modules are NVIDIA's declarations with their meaning in Rust;
  `::base` and `::nvidia::core_definitions` are vendored and evaluated (the noise primitives are MaterialX's noises,
  with a warning). The `::df` tree becomes a closure tree of MaterialX's lobes, parameters become uniforms with their
  ranges and groups as UI hints, and what is dropped or approximated is in `MaterialIr.warnings`. The writer
  (`shadewire_mdl::compile`) prints any closure tree or `surface_unlit` material as a self-contained MDL 1.7 module
  that imports only the standard modules; every vendored MaterialX example passes the MDL SDK's `mdlc` and reads back
  to the same lobes.
- **`Modules`: load once, lower many times.** `shadewire_mdl::Modules` parses each module once with its imports and
  lowers its materials as often as asked, from any number of threads, with `Argument`s in place of parameter
  defaults. A module is named (`::a::b`) or given as a `.mdl` path.
- **CLI:** `.mdl` input wherever a `.mtlx` is read (`--format mdl`), `--mdl-path DIR` for the MDL search path, and
  `--lang mdl` (closure trees by default).
- **Python:** `shadewire.mdl` (`to_ir`, `material_names`, `compile`).
- **Graph builder:** build a MaterialX document in memory from Rust (`DocumentBuilder`) or C (`shadewire_builder_*`),
  with typed values and host source paths in messages (`shadewire_error_source_path` returns one).
- **Distilling closure trees to `open_pbr_surface`.** `IrOptions::distill`, with `open_pbr_surface` accepted, turns a
  material that would open into a closure tree (every MDL material, a pbrlib `surface`, a named model the host does
  not accept) into an `open_pbr_surface` whose fields are IR expressions over the tree's lobes and mix, layer and
  multiply weights (`shadewire_nodes::surface::distill`), after the MDL SDK distiller's `ue4` and
  `transmissive_pbr` targets: hosts that light a fixed model, such as Unreal base materials, take Omniverse's
  `OmniPBR`, `OmniGlass` and `OmniSurface`. Canonical shapes (a diffuse, a dielectric over a diffuse,
  open_pbr_surface's own tree) distill exactly; lobes without a field are dropped with an `approximations` entry
  naming them. CLI: `--distill`. C: `bool distill` appended to `shadewire_mtlx_options` and `shadewire_ir_options`
  (callers with the older `struct_size` read false).
- **MDL: typed arguments.** `shadewire_mdl::to_ir_with_args` takes `MdlArgument`s (floats, int, bool, string,
  texture with a colorspace) in place of a material's parameter defaults, converted to each parameter's declared type
  by MDL's rules; an unknown name or a mismatched type is an error naming the parameter. `Modules::to_ir_with_args`
  does the same on loaded modules. C: `shadewire_mdl_to_ir_args` and `shadewire_mdl_arg` (a `shadewire_value`,
  `is_texture`, `colorspace`), passed with `sizeof(shadewire_mdl_arg)` so the struct can grow.
- **C:** `shadewire_mdl_to_ir`, `shadewire_mdl_material_names` and the `SHADEWIRE_TARGET_MDL` target.

### Breaking changes

- The support libraries are pointer-free, so a language without out parameters can print them:
  `shadewire_floorfrac(x)` returns the fraction alone and `shadewire_bjmix` returns its three words. The generated
  code computes the same values; snapshots of the noise functions moved.
- MaterialX: an element named twice among its siblings in one document (nodes, nodegraphs, outputs, interface
  inputs, a node's inputs) is now an error; included documents merge first-wins, so a diamond include reads.
- `shadewire::Location` has a new public field, `source` (the host's source path, shown in place of file and line):
  breaking for struct literals and exhaustive patterns of `Location`.
- Colorspace names: USD and OCIO aliases (`lin_srgb`, `*_scene`, ACES names, …) resolve to MaterialX's cmlib
  colorspaces.

### MDL reader (`shadewire-mdl`)

- Imports: an unprefixed import looks beside the importing module first; a file off the search path resolves its
  relative and unprefixed imports against its own folder, and is keyed by its path.
- A search-path module that re-exports its own name (Kit's `::base` stub) re-exports the vendored one.
- A failed load is kept and leaves nothing behind; a load that panics leaves `Modules` an error for every later call.
- Hostile modules fail with `Error::Limit`: statements and expressions nest at most 2048 levels, and a material runs
  at most a million statements and calls.
- A top-level variant takes its base's parameters; a cycle of variants is an error.
- A declaration with constructor arguments (`bsdf b(...)`) copies a value of its type.
- A value a run-time select cannot hold, chosen by uniforms, is fixed at the uniforms' values.
- Weighted layers mix the layered top with their base, the weight limited to [0, 1].
- The writer never gives a parameter one of its own names, and every identifier starts with a letter.
- Opt-in test corpora: the MDL SDK's sources and example materials, and Kit's core library.

## 0.2.0 (2026-10-15)

Since 0.1.0.

### Highlights

- **`shadewire-nodes`, the node library as a crate.** The vendored libraries, nodedef resolution and the elaborator
  move out of `shadewire-mtlx`, which is now the MaterialX reader alone. A front end without a document
  (`Elaborator::standalone`) asks for nodes by name (`instantiate`) and finishes a material as a model or a closure
  tree (`finish_model`, `finish_closure`). The IR records the library nodes it was built from (`Dag::compounds`).
- **A MaterialX writer.** `shadewire_mtlx::from_ir` writes any IR back as a 1.39 document, library nodes as single nodes
  through the IR's compounds (`shadewire mtlx`, `shadewire.mtlx.from_ir`, `shadewire_ir_to_mtlx`); IR-only nodes
  (hextile, derivatives) are Shadewire nodedefs the reader also accepts.
- **A Blender front end.** `shadewire-blender` reads the material graph JSON the Blender extension writes and lowers
  it through `shadewire-nodes`: a Principled BSDF is `open_pbr_surface`, Blender's BSDFs a closure tree, its math,
  color, texture and procedural nodes the matching MaterialX nodes, with a warning for every approximation
  (`MaterialIr.warnings`).
- **Blender: material graphs as JSON and MaterialX export.** File > Export/Import > Material Graph (Shadewire JSON)
  saves a material's node tree exactly as Blender holds it and loads it back (`shadewire-blender-graph` version 1);
  the fixtures under `blender/fixtures/graphs` are such dumps. File > Export > MaterialX (Shadewire) writes materials
  through the Blender front end and the MaterialX writer; the USD export dialog's "Shadewire MaterialX" option
  replaces Blender's shader prims with a reference into a .mtlx written beside the .usd.
- **Bevy lights closure trees with MaterialX's lobes**, and builds every model by default (below).
- Every back end also writes `shadewire_eval_ambient` for a closure tree: the albedo split into diffuse and specular,
  for a host's own environment lighting.

### Breaking changes

No compatibility shims: old names are gone.

- **Rust:** `shadewire_mtlx::MtlxOptions` and `ElaborateOptions` are `shadewire_nodes::IrOptions`; `to_ir` takes
  the `Resolver` as its own argument. `shadewire_mtlx::{document, elaborate, element, index, library, parse,
  resolve_nodedef, surface, version}` are `shadewire_nodes::…`. `MaterialIr` lives in `shadewire-nodes`
  (re-exported by `shadewire-mtlx`) and carries `warnings`.
- **Rust:** `LOBE_MODELS` moved from `shadewire_gdshader` to `shadewire`: it picks what the front end accepts, on
  every back end.
- **Bevy:** `BuildOptions::mtlx` is `ir`; its include resolver is the new `BuildOptions.resolver`.
- **CLI:** `--lobes` opens every material into its closure tree on every back end (it was Godot only) and conflicts
  with `--model`; `ir` takes it too. `--transparency` and `--emission-scale` are an error without `--lang gdshader`.
- **IR export JSON:** a `compounds` list (format version unchanged: readers may ignore it).

### Core (`shadewire`)

- `export`: a `sample` whose lookup takes explicit gradients (hextiling) carries `grad: [dx, dy]`, the node indices
  of its uv derivatives; the field is optional and new within format version 1, so a reader that ignores it samples
  with implicit derivatives as before.
- `Op::Fractal2d` (`fractal2d` in the JSON): MaterialX's `fractal2d`, every width, from genglsl `mx_fractal2d_*`.
- Constant folding leaves an op alone when its value would be a NaN or an infinity (`normalize` of a zero vector):
  no JSON or shading language can hold that constant, and the GPU decides.

### MaterialX front end (`shadewire-mtlx`, `shadewire-nodes`)

- The compositing nodes upstream implements only in genglsl (`plus`, `minus`, `difference`, `screen`, `burn`,
  `dodge`; float, color3, color4) lower through Shadewire nodegraphs of existing ops.
- `viewdirection` has a nodedef (`ND_viewdirection_vector3`, world space by default): the specification describes
  it but upstream's libraries ship none.
- A 1.38 `normalmap` with `space="object"` upgrades to `normalize(in * 2 - 1)`, as upstream's upgrade writes it,
  instead of being refused.

### Bevy (`shadewire-bevy`)

- Closure trees (the `surface` model) lit by MaterialX's lobes: Bevy's point, spot and directional lights, shadows
  and contact shadows through `shadewire_eval_bsdf`, in Bevy's light units (the `lobe_calibration` example checks a
  white Lambert lobe against `StandardMaterial` under a directional light, the ambient light and an environment map).
  Indirect light through `shadewire_eval_ambient`'s diffuse and specular split, with nothing to invert: lightmaps,
  irradiance volumes, environment maps and the ambient light. `matlib_render --lobes` renders that way.
- The builder accepts `shadewire_bevy::MODELS` by default, `surface` included, so raw BSDF graphs,
  `UsdPreviewSurface` and `disney_principled` build (as closure trees) instead of failing; `BuildOptions::lobes()`
  opens every material into its lobes, and `gltf_mtlx --lobes` shows it.

### Python, CLI and C API

- `shadewire.blender.to_ir` and `.material_names`; `Ir.warnings`; `shadewire.mtlx.from_ir`.
- `shadewire compile|ir|list|mtlx` read Blender material graphs (`.json`, or `--format blender`); a front end's
  warnings print to stderr. `shadewire mtlx` writes the IR back as MaterialX.
- C API: `shadewire_blender_to_ir` (with `shadewire_ir_options`, the MaterialX options without the resolver),
  `shadewire_blender_material_names`, `shadewire_ir_warnings`, `shadewire_ir_to_mtlx`.

### Packaging

- Eleven crates on crates.io: `shadewire-nodes` and `shadewire-blender` are new. `shadewire-nodes` embeds
  MaterialX's libraries from its own folder (`crates/shadewire-nodes/materialx`).
- macOS Intel wheels build on `macos-15-intel` (GitHub retired `macos-13`).
- `blender/render_preview.py` renders the extensions.blender.org preview image.

### Testing

- The GPU parity test compiles one module per op family: a single module of every case aborted the NVIDIA Vulkan
  driver's compiler.
- Oracle materials for `fractal2d`, the compositing nodes and a 1.38 object-space `normalmap`.
- Blender: the smoke test round-trips material graphs and re-exports every example; the Blender front end has
  per-fixture round trips and MaterialX snapshots.

## 0.1.0 (2026-10-13)

Since `f5039f8` (readme: c example compiles).

### Highlights

- **Four native back ends, no naga.** WGSL, GLSL, HLSL and Metal (MSL) are each a crate of their own that prints
  one shared shader tree. The material's code, the support libraries and everything the languages have in common
  (operator precedence, declaration order, identifiers valid in all four) live in the core crate
  (`shadewire::shader`). naga no longer translates anything; it remains a test-only WGSL validator.
- **Closure trees and MaterialX's own lobes.** A host that accepts the `surface` model gets the material as a
  closure tree (lobes under layer, mix, add and multiply), and every back end writes the functions that evaluate it
  as MaterialX's reference GLSL does: `shadewire_eval_bsdf`, `shadewire_eval_albedo`, `shadewire_eval_emission`.
- **A Bevy integration**, a **Blender add-on** that imports MaterialX as Cycles node trees, and a **Python
  module** with wheels for every Blender platform.

### Breaking changes

No compatibility shims: old names are gone.

- **Rust:** `Compiled` and `CompileOptions` live in `shadewire::shader` (re-exported by every back end);
  `Compiled.wgsl` is `Compiled.code`. `shadewire-wgsl` loses `translate`, `link`, `Target` and its versions,
  `glsl_library`, `reference_host`, the `emit` module and the `translate` feature. `shadewire::Error::Naga` is gone.
- **CLI:** `--lang` is `wgsl|glsl|glsl-es|hlsl|msl` and picks the back end; `--glsl-version N` sets the GLSL
  version. No SPIR-V, and no reference host linked in.
- **C API:** `shadewire_compile(ir, target, options, ...)` replaces `shadewire_wgsl_compile`;
  `shadewire_compile_mtlx` is gone (`shadewire_mtlx_to_ir`, then `shadewire_compile`); `shadewire_compiled_code`
  replaces `shadewire_compiled_wgsl`. `shadewire_translate`, the blob type, `SHADEWIRE_TARGET_SPIRV`, `_WEBGL2` and HLSL
  shader model versions are gone; target kinds are renumbered (WGSL 0, GLSL 1, GLSL ES 2, HLSL 3, MSL 4).
  `SHADEWIRE_ERROR_SHADER` is gone and the error kinds after it are renumbered (IO 6, PANIC 7).
- **Generated code:** WGSL comes from the shared tree: typed `let`s, minimal parentheses, library functions in
  dependency order. Field names avoid the reserved words of all four languages, so a field called `sample` is
  `sample_` everywhere (the reflection keeps the authored names).
- **GLSL bindings** are reflection's numbers (the uniform block at `uniform_binding`, each texture at unit
  `binding`), no longer `32 * group + binding`.

### Core (`shadewire`)

- `shader`: the typed shader tree (`ast`), a parser and type inference for the WGSL subset the support libraries
  are written in, the libraries themselves (`shader/lib`: MaterialX genglsl helpers, noise, hextiling and the pbrlib
  lobes), the material emitter (`material`), the shared compile steps (`lower`, `compile_with`), the printing every
  back end shares (`print`, with a `Syntax` trait and C-family defaults) and test materials (`fixtures`).
- Closure trees for the `surface` model (`ClosureGraph`): lobes and their combinations, with every value a surface
  field. The optimizer prunes closures whose weights fold to zero.
- `export`: the IR as a flat JSON document (`shadewire ir --json`, Python `Ir.to_dict`).
- Geomprop defaults, covered by `structure_hash`.
- `CompileOptions`: `reserve_uniform_binding` keeps the first binding for the uniform block even without uniforms;
  `implicit_derivatives: false` makes the code run in a compute stage (level-0 samples, zero derivatives).

### Back ends

- **WGSL** (`shadewire-wgsl`): the shared tree printed as WGSL; `validate` (feature) checks it with naga.
- **GLSL** (`shadewire-glsl`, new): a GLSL library, desktop from 330 and ES from 300. Combined `sampler2D`s, an
  std140 uniform block, host function prototypes, explicit bindings from GLSL 420 and ES 310.
- **HLSL** (`shadewire-hlsl`, new): an HLSL library for shader model 5.1 and up. `ConstantBuffer` and textures at
  `register(b|t|s{binding}, space{group})`, the uniform block padded to the reflected offsets.
- **MSL** (`shadewire-msl`, new): a Metal library. The functions that read the material's resources take them as
  trailing parameters (Metal has no global resources); the uniform block is padded, with `packed_float3`.
- **Lobes:** WGSL ports of MaterialX's pbrlib GLSL: Oren-Nayar (plain and energy-compensated), Burley,
  translucent, dielectric, conductor and generalized Schlick GGX with energy compensation, exact and Hoffman-Schlick
  Fresnel, thin-film iridescence, Conty-Kulla and Zeltner sheen; uniform, conical, measured and generalized Schlick
  EDFs. The albedo is MaterialX's response to a uniform white environment. Subsurface scatters as Lambertian diffuse;
  hair and volume lobes are not evaluated.

### MaterialX front end (`shadewire-mtlx`)

- pbrlib surface nodes arrive as closure trees for hosts that accept the `surface` model; named models a host does
  not list open through their implementation graphs.
- Stdlib nodegraphs for helpers upstream implements per language (`artistic_ior`, `roughness_anisotropy`,
  `roughness_dual`, `rotate3d`); `subsurface_bsdf`'s radius upgrades to color3.

### Bevy (`shadewire-bevy`, new)

- MaterialX as a `ShadewireMaterial`: a `StandardMaterial` extended with a fragment shader generated for the graph
  (`ShadewirePlugin`, `FromMtlx`). Identical graphs share one shader and pipeline.
- Back faces, coat and transmission turned on in the base when the graph uses them, unlit premultiplied color, a
  cache key from the structure hash, and the `gltf_mtlx` example (a material on a glTF scene, live recompiling).
- Limits: forward rendering, up to 8 textures and 1 KiB of uniforms per material.

### Blender add-on (`blender/shadewire`, new)

- Blender 4.3 or later (conductors use the Metallic BSDF, new in 4.3); the extension's id is `shadewire`.
- File > Import > MaterialX builds Blender material node trees (rendered by Cycles and EEVEE) through Shadewire.
  Every vendored example builds, in both shading modes.
- USD import (Blender 4.4 or later): a `USDHook` builds the MaterialX materials of a USD scene as Blender imports
  it, from the referenced `.mtlx` (also inside a `.usdz`) or from the MaterialX network authored in the USD,
  textures unpacked by the importer. "Fill Materials from MaterialX" rebuilds materials by name for scenes
  imported without it.
- Shading **Principled BSDF** (the default): a `standard_surface`, `open_pbr_surface` or `gltf_pbr` material drives
  one Principled BSDF from its parameters; other models and raw BSDF graphs become their lobes. **MaterialX
  Lobes**: every material as its lobes, one BSDF node each, layered and mixed as MaterialX defines them.
- Uses the `shadewire` Python module (or the CLI); ships one extension zip per platform with its wheels
  (`blender/build_extension.py`).
- Licensed GPL-3.0-or-later, as extensions.blender.org requires of add-ons; everything else stays MIT.

### Python (`shadewire`, new)

- PyO3 against Python's stable ABI from 3.8: one wheel per platform for every CPython from 3.8 (Windows x64/ARM64,
  macOS x64/arm64, manylinux2014 x64/aarch64), built by `.github/workflows/wheels.yml`.
- `shadewire.mtlx` (`to_ir`, `material_names`), `shadewire.Ir` (`optimize`, `dump`, `to_dict`), and
  `shadewire.wgsl`, `.glsl`, `.hlsl`, `.msl`, each a `compile` to `shadewire.Compiled` (`code`, `language`,
  `reflection`, `model_struct`).
- Examples: `wgsl_lobes.py` (a whole WGSL shader around a material), `wgpu_cube.py` (wgpu-py), `gl_cube.py`
  (pygame and OpenGL, a host that takes the `surface` model and lights MaterialX's lobes) and `gl_pbr_cube.py` (the
  same window with the renderer's own metal-roughness BRDF: it takes the named models `standard_surface`,
  `open_pbr_surface` and `gltf_pbr` and maps each model's parameters onto its inputs).

### CLI and C API

- The C API follows the Python module name for name: `shadewire_mtlx_material_names` (a `shadewire_strings` list),
  `shadewire_ir_optimize`, `shadewire_ir_json` (`Ir.to_dict`, format `SHADEWIRE_IR_FORMAT_VERSION`),
  `shadewire_ir_source`, `_source_version`, `_structure_hash`, `shadewire_compiled_language`, and
  `implicit_derivatives` in the compile options. `shadewire_compiled_struct_name` is now
  `shadewire_compiled_model_struct`.
- GLSL versions follow one rule everywhere (`shadewire_glsl::Version::check`): desktop 330 and 400 to 460, ES 300
  to 320. Another version is `Error::UnsupportedTarget` in Rust, `ShadewireError` in Python, an error in the CLI and
  SHADEWIRE_ERROR_INVALID_ARGUMENT in C.
- Python's `Compiled.ir`: the IR the code was printed from.
- `shadewire list` prints a document's materials; `shadewire ir --json` writes the IR document.
- `--reserve-uniform-binding` in the CLI, `reserve_uniform_binding` in the C API's compile options.
- C API includes through the host: `shadewire_mtlx_options` gains `resolve` (a `shadewire_resolve_fn` answering with
  `shadewire_resolution_set` / `_fail`) and `resolve_user_data`; `shadewire_mtlx_list_dependencies` lists a
  document's includes and texture files (`shadewire_dependencies`). Breaking: the `path` parameters are `location`,
  and `shadewire_mtlx_material_names` takes the MaterialX options (for the resolver) after it.
- Python includes through the host, as in C: `shadewire.mtlx.to_ir` and `material_names` take `resolver`, a
  callable `(base, href) -> (location, text)` that raises to fail (called with the GIL; the exception's message is
  the error), and `shadewire.mtlx.list_dependencies(text, location=None)` returns `{"includes", "files"}`. Tests in
  `crates/shadewire-py/tests` (pytest, against an installed module).

### Packaging

- Ready for crates.io (nine crates, `cargo publish --workspace`), PyPI (six abi3 wheels and the sdist) and
  extensions.blender.org (one zip holding the wheel of every platform Blender ships for): see `RELEASING.md`.
- `shadewire-mtlx` embeds MaterialX's libraries from its own folder (`crates/shadewire-mtlx/materialx`).
- `rust-version` is 1.88; `shadewire-bevy` needs 1.97.

### Testing

- Every back end compiles the shared test materials with the real compiler when installed: naga (WGSL),
  glslangValidator (GLSL 330, 420, 450, ES 300, 310), dxc (HLSL as a library and as a pixel shader, HLSL 2018 and
  2021) and Apple's Metal compiler (MSL). `SHADEWIRE_REQUIRE_TOOLS=1` makes a missing one a failure.
- The MaterialX acceptance test compiles all 54 vendored examples with every back end and validates the code.
- The GPU parity test (interpreter against the generated WGSL) passes on Windows (Vulkan) and macOS (Metal).

### Known limitations

- Light arriving from behind the surface is not transmitted through dielectrics (as in MaterialX's GLSL); no
  environment lighting or direction sampling yet.
- No translation between named models: a host gets a material only in its authored model (a `standard_surface`
  material is refused by a host that accepts only `gltf_pbr`).
- No SPIR-V output.
