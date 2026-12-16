//! The Unreal graph front end (Python's `shadewire.unreal`): `shadewire_unreal_to_ir`, `shadewire_unreal_material_names`.

use std::os::raw::c_char;
use std::panic::AssertUnwindSafe;

use crate::error::{CapiError, shadewire_error};
use crate::guard::guarded;
use crate::ir::shadewire_ir;
use crate::names::shadewire_strings;
use crate::options::{read_ir_options, shadewire_ir_options};
use crate::status::shadewire_status;
use crate::strings::{opt_cstr, text_arg};

/// Lowers an Unreal material graph document `text` (`len` bytes of UTF-8, not NUL-terminated; the JSON the Unreal
/// plugin writes) to the IR and writes the handle to `out`. `material` selects a material by name or object path
/// (NULL for the document's only one: SHADEWIRE_ERROR_MATERIAL when it has several); `options` may
/// be NULL for the defaults. The IR is not optimized. The front end's warnings are read with `shadewire_ir_warnings`.
/// `*out` is written only on success.
///
/// # Safety
/// As `shadewire_mtlx_to_ir`, with `options` NULL or valid (see `shadewire_ir_options`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shadewire_unreal_to_ir(
    text: *const c_char,
    len: usize,
    material: *const c_char,
    options: *const shadewire_ir_options,
    out: *mut *mut shadewire_ir,
    error: *mut *mut shadewire_error,
) -> shadewire_status {
    unsafe {
        guarded(
            error,
            AssertUnwindSafe(|| {
                if out.is_null() {
                    return Err(CapiError::Argument("out is NULL".to_string()));
                }
                let text = text_arg(text, len)?;
                let material = opt_cstr(material)?;
                let options = read_ir_options(options)?;
                let ir = shadewire_unreal::to_ir(text, material, &options)?;
                *out = Box::into_raw(Box::new(shadewire_ir::new(ir)));
                Ok(())
            }),
        )
    }
}

/// `shadewire_unreal_to_ir_with`'s `extras` bit: the material's AmbientOcclusion pin, when linked, as one more
/// surface field `occlusion` (a float, clamped to 0..1).
pub const SHADEWIRE_UNREAL_OCCLUSION: u32 = 1;
/// `shadewire_unreal_to_ir_with`'s `extras` bit: what the material writes into runtime virtual textures, each linked
/// input of its Runtime Virtual Texture Output as a surface field `rvt_<input>` (`rvt_basecolor`, `rvt_worldheight`,
/// ...), which `shadewire_ir_to_mtlx` writes as nodegraph outputs of those names.
pub const SHADEWIRE_UNREAL_VIRTUAL_TEXTURE_OUTPUT: u32 = 2;

/// As `shadewire_unreal_to_ir`, with the surface fields the `extras` bits (`SHADEWIRE_UNREAL_*`) ask for and,
/// when `landscape` is not NULL, the landscape's paint layers read from their images instead of the geomprops
/// `landscape_layer_<name>`. `landscape` is the `landscape.json` the plugin's layer export writes (`landscape_len`
/// bytes of UTF-8, not NUL-terminated); `layers_folder` (NULL for none) is the folder its images are referenced
/// under, `/`-separated (`"layers"` makes `layers/Grass.png`). Unknown `extras` bits are SHADEWIRE_ERROR_ARGUMENT.
/// `*out` is written only on success.
///
/// # Safety
/// As `shadewire_unreal_to_ir`; `landscape` NULL or holding `landscape_len` readable bytes, `layers_folder` NULL or
/// NUL-terminated.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn shadewire_unreal_to_ir_with(
    text: *const c_char,
    len: usize,
    material: *const c_char,
    options: *const shadewire_ir_options,
    extras: u32,
    landscape: *const c_char,
    landscape_len: usize,
    layers_folder: *const c_char,
    out: *mut *mut shadewire_ir,
    error: *mut *mut shadewire_error,
) -> shadewire_status {
    unsafe {
        guarded(
            error,
            AssertUnwindSafe(|| {
                if out.is_null() {
                    return Err(CapiError::Argument("out is NULL".to_string()));
                }
                let known = SHADEWIRE_UNREAL_OCCLUSION | SHADEWIRE_UNREAL_VIRTUAL_TEXTURE_OUTPUT;
                if extras & !known != 0 {
                    return Err(CapiError::Argument(format!("unknown extras bits {:#x}", extras & !known)));
                }
                let text = text_arg(text, len)?;
                let material = opt_cstr(material)?;
                let options = read_ir_options(options)?;
                let extras = shadewire_unreal::Extras {
                    occlusion: extras & SHADEWIRE_UNREAL_OCCLUSION != 0,
                    virtual_texture_output: extras & SHADEWIRE_UNREAL_VIRTUAL_TEXTURE_OUTPUT != 0,
                };
                let ir = if landscape.is_null() {
                    shadewire_unreal::to_ir_with(text, material, &options, extras)?
                } else {
                    let landscape = text_arg(landscape, landscape_len)?;
                    let folder = opt_cstr(layers_folder)?.unwrap_or("");
                    let layers = shadewire_unreal::LandscapeLayers::parse(landscape, folder)?;
                    shadewire_unreal::to_ir_with_layers(text, material, &options, extras, &layers)?
                };
                *out = Box::into_raw(Box::new(shadewire_ir::new(ir)));
                Ok(())
            }),
        )
    }
}

/// The names of an Unreal graph document's materials, in document order, written to `out`. `text` and `len` as
/// `shadewire_unreal_to_ir`. `*out` is written only on success.
///
/// # Safety
/// `text` must hold `len` readable bytes (NULL is reported, not dereferenced); `out` must be valid for writing a
/// pointer and `error` NULL or valid for writing a pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shadewire_unreal_material_names(
    text: *const c_char,
    len: usize,
    out: *mut *mut shadewire_strings,
    error: *mut *mut shadewire_error,
) -> shadewire_status {
    unsafe {
        guarded(
            error,
            AssertUnwindSafe(|| {
                if out.is_null() {
                    return Err(CapiError::Argument("out is NULL".to_string()));
                }
                let text = text_arg(text, len)?;
                let names = shadewire_unreal::material_names(text)?;
                *out = Box::into_raw(Box::new(shadewire_strings::new(names)));
                Ok(())
            }),
        )
    }
}
