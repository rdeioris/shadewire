//! Custom expressions: Unreal HLSL, carried to the host as a host stub with source code. Expression `C` is a call
//! of the stub `unreal_custom_<hash>` (nodedef `ND_unreal_custom_<hash>`, the hash of everything that makes the
//! function: the code, its defines, the inputs and the outputs), with
//!
//! - an input per value input of `C`, named as in `C`, of the type of what is linked to it (a float, `vector2`,
//!   `vector3` or `vector4`; an unlinked input reads 0 as a float);
//! - a texture input per input linked to a texture object, named as in `C` (the code samples it with
//!   `<name>Sampler`, as Unreal declares it);
//! - an output `out` of `C`'s output type, the code's return value, then an output per additional output of `C`,
//!   named as in `C` (the code writes them as `inout` parameters); every output defaults to 0;
//! - derivatives (`StubDecl::derivatives`): a host without screen-space derivatives gets the inputs' and returns the
//!   outputs';
//! - its code: target `unreal_hlsl`, the source the `#define`s of `C` (`AdditionalDefines`), one per line, then
//!   `C`'s code.
//!
//! PixelDepth, which such code often reads to fade with distance, is the host stub `unreal_pixel_depth`: no
//! inputs, one float output `out`, the view depth in Unreal's units (centimetres), 1 when the host does not answer
//! it (as before it was carried).
//!
//! A host that cannot compile the code reads the outputs' defaults, as for any stub. Material attributes outputs
//! and include files are not carried: such an expression reads as 0.

use shadewire::{
    AddressMode, Error, FilterMode, Node as IrNode, NodeId, NodeKind, StubCode, StubDecl, TextureDesc, Type, Value,
};

use super::{Lowerer, fallback, texture, vector_type};
use crate::document::Expression;

/// The prefix of a Custom expression's stub name.
pub const CUSTOM_PREFIX: &str = "unreal_custom_";

/// The target of a Custom expression's code.
pub const CUSTOM_TARGET: &str = "unreal_hlsl";

/// The number of components of a `ECustomMaterialOutputType`, `None` for material attributes or an unknown type.
fn output_width(ty: &str) -> Option<usize> {
    match ty {
        "CMOT_Float1" => Some(1),
        "CMOT_Float2" => Some(2),
        "CMOT_Float3" => Some(3),
        "CMOT_Float4" => Some(4),
        _ => None,
    }
}

/// The items of an array property, each an object.
fn items<'x>(x: &'x Expression, key: &str) -> Vec<&'x serde_json::Map<String, serde_json::Value>> {
    x.properties.get(key).and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|i| i.as_object()).collect()).unwrap_or_default()
}

fn text<'x>(item: &'x serde_json::Map<String, serde_json::Value>, key: &str) -> &'x str {
    item.get(key).and_then(|v| v.as_str()).unwrap_or("")
}

/// FNV-1a, 64 bits: a hash that does not change between builds or platforms.
fn fnv(parts: &[&str]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for part in parts {
        for b in part.bytes().chain([0xff]) {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
    }
    h
}

/// Output `out` (0 the return value, then the additional outputs) of the Custom expression `x`.
pub fn custom(l: &mut Lowerer, f: usize, x: &Expression, out: usize) -> Result<NodeId, Error> {
    let o = l.origin(f, x);
    let Some(width) = output_width(x.text("OutputType").unwrap_or("CMOT_Float1")) else {
        l.warn(f, x, "material attributes output not supported, read as 0");
        return Ok(l.zero(1, &o));
    };
    let mut outputs = vec![("out".to_string(), width)];
    for item in items(x, "AdditionalOutputs") {
        let Some(w) = output_width(text(item, "OutputType")) else {
            l.warn(f, x, "material attributes output not supported, read as 0");
            return fallback::neutral(l, f, x);
        };
        outputs.push((text(item, "OutputName").to_string(), w));
    }
    if x.properties.get("IncludeFilePaths").and_then(|v| v.as_array()).is_some_and(|a| !a.is_empty()) {
        l.warn(f, x, "include files not supported, Custom HLSL replaced by 0");
        return Ok(l.zero(outputs.get(out).map_or(1, |o| o.1), &o));
    }
    let code = x.text("Code").unwrap_or("").to_string();
    let defines: String = items(x, "AdditionalDefines")
        .into_iter()
        .map(|d| format!("#define {} {}\n", text(d, "DefineName"), text(d, "DefineValue")))
        .collect();
    // The inputs, in order: values lowered, texture objects resolved to their texture.
    let mut inputs: Vec<(String, Type)> = Vec::new();
    let mut args: Vec<NodeId> = Vec::new();
    let mut texture_names: Vec<String> = Vec::new();
    let mut textures: Vec<usize> = Vec::new();
    for (index, item) in items(x, "Inputs").into_iter().enumerate() {
        let name = text(item, "InputName").to_string();
        if name.is_empty() {
            continue;
        }
        let from = x.input_at(index).and_then(|i| i.from.clone());
        if let Some(path) = from.as_ref().and_then(|from| texture::linked_texture_path(l, f, &from.0)) {
            let t = texture::sampler_texture(l, f, x, &path, "SSM_FromTextureAsset");
            let mode = |m: &str| AddressMode::from_mtlx(m).unwrap_or(AddressMode::Periodic);
            let desc = TextureDesc {
                file: t.file,
                colorspace: t.colorspace,
                address_u: mode(t.u_mode),
                address_v: mode(t.v_mode),
                filter: FilterMode::from_mtlx(t.filter).unwrap_or(FilterMode::Linear),
            };
            textures.push(l.e.dag.add_texture(desc));
            texture_names.push(name);
            continue;
        }
        let value = match l.input_at(f, x, index)? {
            Some(v) => v,
            None => {
                l.warn(f, x, format!("input {name} is not linked, read as 0"));
                l.k(0.0, &o)
            }
        };
        let n = l.dims(value).clamp(1, 4);
        let value = l.cast(value, n, &o)?;
        inputs.push((name, vector_type(n)));
        args.push(value);
    }
    let mut parts: Vec<String> = vec![defines.clone(), code.clone()];
    parts.extend(inputs.iter().map(|(n, t)| format!("{n}:{}", t.mtlx_name())));
    parts.extend(texture_names.iter().map(|n| format!("{n}:texture")));
    parts.extend(outputs.iter().map(|(n, w)| format!("{n}>{w}")));
    let refs: Vec<&str> = parts.iter().map(String::as_str).collect();
    let name = format!("{CUSTOM_PREFIX}{:016x}", fnv(&refs));
    let decl = StubDecl {
        origin: format!("ND_{name}"),
        name,
        inputs,
        outputs: outputs.iter().map(|(n, w)| (n.clone(), vector_type(*w), Value::zero(vector_type(*w)))).collect(),
        textures: texture_names,
        derivatives: true,
        code: Some(StubCode { target: CUSTOM_TARGET.to_string(), source: format!("{defines}{code}") }),
    };
    let Some(&(_, w)) = outputs.get(out) else {
        return Err(Error::BadValue { at: crate::document::at(&x.name), message: format!("Custom has no output {out}") });
    };
    let ty = vector_type(w);
    let stub = l.e.dag.add_stub(decl);
    Ok(l.e.dag.add(IrNode { kind: NodeKind::Stub { stub, args, output: out, textures }, ty, origin: o }))
}

/// The name of the PixelDepth stub.
pub const PIXEL_DEPTH: &str = "unreal_pixel_depth";

/// PixelDepth: the stub `unreal_pixel_depth`.
pub fn pixel_depth(l: &mut Lowerer, f: usize, x: &Expression) -> Result<NodeId, Error> {
    let o = l.origin(f, x);
    let decl = StubDecl {
        name: PIXEL_DEPTH.to_string(),
        origin: format!("ND_{PIXEL_DEPTH}"),
        outputs: vec![("out".to_string(), Type::Float, Value::Float(1.0))],
        ..StubDecl::default()
    };
    let stub = l.e.dag.add_stub(decl);
    Ok(l.e.dag.add(IrNode { kind: NodeKind::Stub { stub, args: Vec::new(), output: 0, textures: Vec::new() }, ty: Type::Float, origin: o }))
}
