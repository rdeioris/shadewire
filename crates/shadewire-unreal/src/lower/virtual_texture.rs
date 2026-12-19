//! Runtime virtual textures, as a convention on host stubs and functions. Asset `A` of material type `T` is the
//! nodedef `ND_unreal_vt_<A>` (node `unreal_vt_<A>`): input `position` (Unreal's world space, centimetres), an
//! output per channel `T` stores, in lower case, defaulting to 0 (what Unreal gives where no volume covers the
//! point). A sample is a call of its stub; a writer (a primitive drawing the material into virtual textures,
//! [`WriterContext`]) gets one function per texture implementing its nodedef from the material's Runtime Virtual
//! Texture Output.

use std::collections::HashMap;

use shadewire::{Dag, Error, Location, Node as IrNode, NodeId, NodeKind, StubDecl, Type, Value};
use shadewire_nodes::{Elaborator, IrOptions, Synthetic};

use super::{Lowerer, landscape, params, short};
use crate::document::{Document, Expression, Material, at};

/// The width of each output of a runtime virtual texture sample: BaseColor, Specular, Roughness, Normal,
/// WorldHeight, Mask, Displacement, Mask4.
pub const VIRTUAL_TEXTURE_OUTPUTS: [usize; 8] = [3, 1, 1, 3, 1, 1, 1, 4];

/// The sample outputs, in order, which are also the names of the Runtime Virtual Texture Output's inputs.
pub const VIRTUAL_TEXTURE_CHANNELS: [&str; 8] =
    ["BaseColor", "Specular", "Roughness", "Normal", "WorldHeight", "Mask", "Displacement", "Mask4"];

/// The output class every Runtime Virtual Texture Output has, without `MaterialExpression`.
const OUTPUT_CLASS: &str = "RuntimeVirtualTextureOutput";

/// A virtual texture a primitive draws the material into: the asset (its object path, `/Game/RVT/RVT_Env.RVT_Env`,
/// or name) and its material type (`ERuntimeVirtualTextureMaterialType`'s name, `BaseColor_Normal_Specular`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VirtualTextureWrite {
    pub asset: String,
    pub material_type: String,
}

/// A landscape's place in the world, for a landscape material's functions: texture coordinate 0 (landscape
/// coordinates, in quads) is `(position.xy - location.xy) / quad_size`. A landscape is not rotated.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LandscapeTransform {
    /// The landscape actor's location, in centimetres.
    pub location: [f64; 3],
    /// The size of a quad along X and Y, in centimetres (the actor's scale).
    pub quad_size: [f64; 2],
}

/// What the lowering of a writer is told: which virtual textures the primitives it is written for draw the material
/// into (Unreal's "Draw in Virtual Textures", a property of each primitive, not of the material), and for a
/// landscape material, the landscape's transform.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WriterContext {
    pub writes: Vec<VirtualTextureWrite>,
    pub landscape: Option<LandscapeTransform>,
}

impl LandscapeTransform {
    /// The transform in a `landscape.json` (the plugin's layer export): its `location` and the X and Y of its
    /// `scale`. A rotated landscape is an error.
    pub fn parse(text: &str) -> Result<LandscapeTransform, Error> {
        #[derive(serde::Deserialize)]
        struct Transform {
            location: [f64; 3],
            #[serde(default)]
            rotation: [f64; 3],
            scale: [f64; 3],
        }
        let at = || Location { file: None, line: 0, path: "landscape.json".to_string(), source: None };
        let t: Transform = serde_json::from_str(text).map_err(|e| Error::Parse { at: at(), message: e.to_string() })?;
        if t.rotation.iter().any(|r| *r != 0.0) {
            let message =
                format!("the landscape is rotated ({:?}): only an unrotated landscape is supported", t.rotation);
            return Err(Error::BadValue { at: at(), message });
        }
        if t.scale[0] == 0.0 || t.scale[1] == 0.0 {
            return Err(Error::BadValue { at: at(), message: format!("scale {:?}", t.scale) });
        }
        Ok(LandscapeTransform { location: t.location, quad_size: [t.scale[0], t.scale[1]] })
    }
}

/// The outputs a runtime virtual texture of material type `ty` (its `MaterialType`) stores, as Unreal names the
/// channels; all of them for a type this does not know.
pub fn stored_channels(ty: Option<&str>) -> &'static [&'static str] {
    match ty {
        Some("BaseColor") => &["BaseColor"],
        Some("BaseColor_Normal_Roughness") => &["BaseColor", "Normal", "Roughness"],
        Some("BaseColor_Normal_Specular") | Some("BaseColor_Normal_Specular_YCoCg") => {
            &["BaseColor", "Normal", "Specular", "Roughness"]
        }
        Some("BaseColor_Normal_Specular_Mask_YCoCg") => &["BaseColor", "Normal", "Specular", "Roughness", "Mask"],
        Some("WorldHeight") => &["WorldHeight"],
        Some("Displacement") => &["Displacement"],
        Some("Mask4") => &["Mask4"],
        _ => &VIRTUAL_TEXTURE_CHANNELS,
    }
}

/// The type of a channel's output: BaseColor a color3, Normal a vector3 (unpacked, world space), Mask4 a vector4,
/// the others floats.
fn channel_type(channel: &str) -> Type {
    match channel {
        "BaseColor" => Type::Color3,
        "Normal" => Type::Vector3,
        "Mask4" => Type::Vector4,
        _ => Type::Float,
    }
}

/// The asset as a stub names it, so two assets of one name in different folders do not share a stub. An object path
/// (`/Game/Env/RVT_Height.RVT_Height`) gives its package path without the `/Game/` mount point (a plugin's mount
/// stays, as the first component: `/MyPlugin/RVT/RVT_Height.RVT_Height` is `MyPlugin_RVT_RVT_Height`), followed by
/// the object name unless it repeats the package's last component, the separators made `_`: `Env_RVT_Height`. A
/// bare name, without `/`, is its object name (after the last `.`). Then anything but letters, digits and `_` is
/// made `_`, runs of `_` made one and leading and trailing ones dropped (a stub name has neither), and an empty name
/// is `unnamed`.
pub fn virtual_texture_name(asset: &str) -> String {
    let path = match asset.contains('/') {
        false => asset.rsplit('.').next().unwrap_or(asset).to_string(),
        true => {
            let last = asset.rsplit('/').next().unwrap_or("");
            let (package, object) = match last.split_once('.') {
                Some((_, object)) => (&asset[..asset.len() - object.len() - 1], Some(object)),
                None => (asset, None),
            };
            let mut parts: Vec<&str> = package.split('/').filter(|p| !p.is_empty()).collect();
            if parts.first() == Some(&"Game") {
                parts.remove(0);
            }
            if let Some(object) = object.filter(|o| parts.last() != Some(o)) {
                parts.push(object);
            }
            parts.join("_")
        }
    };
    let mut name = String::with_capacity(path.len());
    for c in path.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }) {
        if !(c == '_' && name.ends_with('_')) {
            name.push(c);
        }
    }
    let name = name.trim_matches('_');
    if name.is_empty() { "unnamed".to_string() } else { name.to_string() }
}

/// The stub of virtual texture `asset` of material type `ty`: `ND_unreal_vt_<A>`, node `unreal_vt_<A>`, input
/// `position`, an output per stored channel in lower case, defaulting to 0.
pub fn virtual_texture_stub(asset: &str, ty: Option<&str>) -> StubDecl {
    let name = format!("unreal_vt_{}", virtual_texture_name(asset));
    let outputs = stored_channels(ty)
        .iter()
        .map(|c| {
            let ty = channel_type(c);
            (c.to_ascii_lowercase(), ty, Value::zero(ty))
        })
        .collect();
    StubDecl {
        origin: format!("ND_{name}"),
        name,
        inputs: vec![("position".to_string(), Type::Vector3)],
        outputs,
        ..StubDecl::default()
    }
}

/// `decl` in the dag's stubs, the one already there when equal; another of its name is an error (one asset sampled
/// with two material types).
fn add_stub(l: &mut Lowerer, decl: StubDecl, origin: &str) -> Result<usize, Error> {
    if l.e.dag.stubs.iter().any(|s| s.name == decl.name && *s != decl) {
        return Err(Error::BadValue {
            at: at(origin),
            message: format!("the virtual texture {} is sampled with two material types", decl.name),
        });
    }
    Ok(l.e.dag.add_stub(decl))
}

/// A runtime virtual texture is rendered by the scene that holds it (a landscape writing its material into it), so
/// there is none in the graph. A material that writes one (a Runtime Virtual Texture Output) and samples one is a
/// landscape drawn from its own virtual texture: at a pixel, the sample reads back what the material writes there,
/// so each output is the matching input of the material's output node (0 where it writes nothing), at full
/// resolution where Unreal reads the texture's. Any other sample is a call of the texture's stub
/// ([`virtual_texture_stub`]) at the sample's `WorldPosition` when linked, else at the shading point; outputs the
/// texture's material type does not store read 0. The host answers the call with what the writers draw into the
/// texture at that XY (their functions); without a host the outputs read their defaults, 0: materials that blend
/// toward the virtual texture by height (`WorldPosition.z - WorldHeight`) then take their own side above the world
/// origin.
pub fn virtual_texture(l: &mut Lowerer, f: usize, x: &Expression, out: usize) -> Result<NodeId, Error> {
    let o = l.origin(f, x);
    let texture = x.text("VirtualTexture").unwrap_or("").to_string();
    let width = VIRTUAL_TEXTURE_OUTPUTS.get(out).copied().unwrap_or(1);
    let channel = VIRTUAL_TEXTURE_CHANNELS.get(out).copied().unwrap_or("");
    let writer = l.frames[0].exprs.values().copied().find(|e| short(&e.class) == OUTPUT_CLASS);
    if let Some(writer) = writer {
        l.warn(
            f,
            x,
            format!(
                "reads the virtual texture {texture} as what the material's own Runtime Virtual Texture Output writes"
            ),
        );
        return match writer.input(channel).and_then(|i| i.from.clone().map(|from| (from, i.mask))) {
            Some((from, mask)) => {
                let value = l.link(0, &from, mask)?;
                l.cast(value, width, &o)
            }
            None => Ok(l.zero(width, &o)),
        };
    }
    let material_type = x.text("MaterialType");
    if !stored_channels(material_type).contains(&channel) || texture.is_empty() {
        return Ok(l.zero(width, &o));
    }
    if x.input("Coordinates").is_some_and(|i| i.from.is_some()) {
        l.warn(f, x, "its Coordinates are not read: the call samples the texture at its world position");
    }
    let decl = virtual_texture_stub(&texture, material_type);
    let name = decl.name.clone();
    let output = decl.outputs.iter().position(|(n, ..)| *n == channel.to_ascii_lowercase()).expect("a stored channel");
    let ty = decl.outputs[output].1;
    let stub = add_stub(l, decl, &o)?;
    let position = sample_position(l, f, x)?;
    l.warn(f, x, format!("the runtime virtual texture {texture} is a call of the host stub {name} (0 by default)"));
    let call =
        l.e.dag.add(IrNode { kind: NodeKind::Stub { stub, args: vec![position], output, textures: Vec::new() }, ty, origin: o.clone() });
    l.cast(call, width, &o)
}

/// Where a sample reads: its WorldPosition input when linked, else the shading point, in Unreal's world. Lowered
/// once per sample, so its outputs share one call.
fn sample_position(l: &mut Lowerer, f: usize, x: &Expression) -> Result<NodeId, Error> {
    let key = (f, x.name.clone());
    if let Some(&id) = l.sample_positions.get(&key) {
        return Ok(id);
    }
    let o = l.origin(f, x);
    let linked = ["WorldPosition", "World Position"].iter().find_map(|n| x.input(n).filter(|i| i.from.is_some()));
    let position = match linked {
        Some(input) => {
            let from = input.from.clone().expect("linked");
            let value = l.link(f, &from, input.mask)?;
            l.cast(value, 3, &o)?
        }
        None => l.world_position(&o)?,
    };
    l.sample_positions.insert(key, position);
    Ok(position)
}

/// The functions `writer` asks for: for each virtual texture it writes (each once), `ND_unreal_vt_<A>` implemented
/// from the material's Runtime Virtual Texture Output, with the lowering's warnings. A material without one writes
/// no function, with a warning.
pub fn writer_functions(
    doc: &Document,
    material: &Material,
    options: &IrOptions,
    layers: Option<&landscape::LandscapeLayers>,
    writer: &WriterContext,
) -> Result<(Vec<Dag>, Vec<String>), Error> {
    let mut decls: Vec<StubDecl> = Vec::new();
    for write in &writer.writes {
        let decl = virtual_texture_stub(&write.asset, Some(&write.material_type));
        match decls.iter().find(|d| d.name == decl.name) {
            Some(d) if *d == decl => {}
            Some(_) => {
                return Err(Error::BadValue {
                    at: at(&write.asset),
                    message: format!("the virtual texture {} is written with two material types", decl.name),
                });
            }
            None => decls.push(decl),
        }
    }
    let mut functions = Vec::with_capacity(decls.len());
    let mut warnings = Vec::new();
    for decl in decls {
        match writer_function(doc, material, options, layers, writer.landscape, decl.clone())? {
            Some((dag, lowered)) => {
                functions.push(dag);
                warnings.extend(lowered);
            }
            None => warnings.push(format!(
                "{}: draws into the virtual texture {} but has no Runtime Virtual Texture Output: no function for it",
                material.name, decl.name
            )),
        }
    }
    let mut seen = Vec::new();
    warnings.retain(|w| match seen.contains(w) {
        true => false,
        false => {
            seen.push(w.clone());
            true
        }
    });
    Ok((functions, warnings))
}

/// The function implementing `decl` from the material's Runtime Virtual Texture Output, evaluated at `position`:
/// the material's world position reads are `position`, texture coordinate 0 a function of it on a landscape,
/// values constants (a function has no uniforms). A stored channel the output does not write is 0, but
/// `worldheight`, which is `position.z`.
fn writer_function(
    doc: &Document,
    material: &Material,
    options: &IrOptions,
    layers: Option<&landscape::LandscapeLayers>,
    landscape: Option<LandscapeTransform>,
    decl: StubDecl,
) -> Result<Option<(Dag, Vec<String>)>, Error> {
    let (base, values, mut warnings) = params::resolve(doc, material)?;
    let Some(writer) = base.expressions.iter().find(|x| short(&x.class) == OUTPUT_CLASS) else {
        return Ok(None);
    };
    let options = IrOptions { values_as_uniforms: false, ..options.clone() };
    let synthetic = Synthetic::new();
    let e = Elaborator::standalone(&synthetic, &options);
    let mut l = Lowerer::new(e, doc, base, values);
    l.landscape_layers = layers.cloned();
    l.landscape = landscape;
    let params = l.e.begin_function(decl.clone());
    l.position = Some(params[0]);
    let o = l.origin(0, writer);
    let mut outputs = Vec::with_capacity(decl.outputs.len());
    for (name, ty, _) in &decl.outputs {
        let channel = VIRTUAL_TEXTURE_CHANNELS.iter().find(|c| c.to_ascii_lowercase() == *name).expect("a channel");
        let width = ty.component_count();
        let value = match writer.input(channel).and_then(|i| i.from.clone().map(|from| (from, i.mask))) {
            Some((from, mask)) => {
                let value = l.link(0, &from, mask)?;
                l.cast(value, width, &o)?
            }
            None if *channel == "WorldHeight" => l.channel(params[0], 2, &o)?,
            None => l.zero(width, &o),
        };
        outputs.push(if *ty == Type::Color3 { l.color3(value, &o)? } else { value });
    }
    let Lowerer { e, warnings: mut lowered, .. } = l;
    let dag = e.finish_function(&outputs)?;
    warnings.append(&mut lowered);
    Ok(Some((dag, warnings)))
}

/// The positions of the samples lowered so far, by frame and expression.
pub type SamplePositions = HashMap<(usize, String), NodeId>;
