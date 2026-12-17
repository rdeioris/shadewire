//! The back ends (Python's `shadewire.wgsl`, `.glsl`, `.hlsl`, `.msl`, `.mdl`): the IR to code and reflection, as the opaque
//! `shadewire_compiled` handle (Python's `shadewire.Compiled`).

use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::panic::AssertUnwindSafe;
use std::sync::OnceLock;

use shadewire::shader::{CompileOptions, Compiled};
use shadewire_mdl::MdlOptions;

use crate::error::{CapiError, shadewire_error};
use crate::guard::guarded;
use crate::ir::{borrow as borrow_ir, shadewire_ir};
use crate::options::{read_compile, shadewire_compile_options};
use crate::status::shadewire_status;
use crate::strings::{c_string, cached_out, null_str, out_str};
use crate::target::{Backend, backend, shadewire_target};

/// A compiled material: the code in its language (the model's struct, `shadewire_eval_surface()`, the closure
/// functions, declarations of the host functions it calls), its reflection, and the IR the code was printed from
/// (optimized when the options asked for it). Free it with `shadewire_compiled_free`.
pub struct shadewire_compiled {
    pub(crate) compiled: Compiled,
    language: &'static CStr,
    code: CString,
    opacity_code: Option<CString>,
    reflection_json: CString,
    function_json: Vec<CString>,
    model_struct: CString,
    dump: OnceLock<CString>,
}

fn json(reflection: &shadewire::Reflection) -> Result<CString, CapiError> {
    let text = serde_json::to_string_pretty(reflection)
        .map_err(|e| CapiError::Internal(format!("reflection could not be serialised: {e}")))?;
    Ok(c_string(text))
}

fn build(
    dag: &shadewire::Dag,
    functions: &[shadewire::Dag],
    source: &shadewire::SourceInfo,
    options: &CompileOptions,
    target: Backend,
) -> Result<shadewire_compiled, CapiError> {
    let (compiled, language) = match target {
        Backend::Wgsl => (shadewire_wgsl::compile_with_functions(dag, functions, source, options)?, c"wgsl"),
        Backend::Glsl(version) => {
            (shadewire_glsl::compile_with_functions(dag, functions, source, options, version)?, c"glsl")
        }
        Backend::Hlsl => (shadewire_hlsl::compile_with_functions(dag, functions, source, options)?, c"hlsl"),
        Backend::Msl => (shadewire_msl::compile_with_functions(dag, functions, source, options)?, c"msl"),
        Backend::Mdl if !functions.is_empty() => {
            return Err(CapiError::Argument("an MDL module has no host to call functions".to_string()));
        }
        Backend::Mdl => {
            let mdl = MdlOptions { optimize: options.optimize, ..MdlOptions::default() };
            (shadewire_mdl::compile(dag, source, &mdl)?, c"mdl")
        }
    };
    let function_json = compiled.functions.iter().map(json).collect::<Result<_, _>>()?;
    Ok(shadewire_compiled {
        language,
        code: c_string(compiled.code.clone()),
        opacity_code: compiled.opacity_code.clone().map(c_string),
        reflection_json: json(&compiled.reflection)?,
        function_json,
        model_struct: c_string(compiled.reflection.contract.struct_name.clone()),
        dump: OnceLock::new(),
        compiled,
    })
}

/// Compiles `ir` to the code of `target` and its reflection and writes the handle to `out`. `options` may be NULL for
/// the defaults. `*out` is written only on success.
///
/// # Safety
/// `ir` must be a live handle (NULL is an error); `options` NULL or valid (see `shadewire_compile_options`); `out`
/// valid for writing a pointer; `error` NULL or valid for writing a pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shadewire_compile(
    ir: *const shadewire_ir,
    target: shadewire_target,
    options: *const shadewire_compile_options,
    out: *mut *mut shadewire_compiled,
    error: *mut *mut shadewire_error,
) -> shadewire_status {
    unsafe {
        guarded(
            error,
            AssertUnwindSafe(|| {
                if out.is_null() {
                    return Err(CapiError::Argument("out is NULL".to_string()));
                }
                let ir = borrow_ir(ir)?;
                let target = backend(target)?;
                let options = read_compile(options)?;
                *out = Box::into_raw(Box::new(build(&ir.dag, &[], &ir.source, &options, target)?));
                Ok(())
            }),
        )
    }
}

/// `shadewire_compile` of the material `ir` with `function_count` functions (`functions`, IR handles from
/// `shadewire_mtlx_function_ir`) compiled into its code, so the host can define a stub as a call of the function of
/// its nodedef (`shadewire_fn_<name>`) in the same module. Each function's resources are its own, bound after the
/// material's (and the functions' before it); `shadewire_compiled_function_reflection_json` reads its reflection.
/// Fails when `ir` is a function, a handle in `functions` is not one, two functions have one name, or a function's
/// signature differs from the stub of its nodedef the material calls; MDL takes no functions. `functions` may be
/// NULL when `function_count` is 0.
///
/// # Safety
/// As `shadewire_compile`; `functions` must be NULL or hold `function_count` live handles.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shadewire_compile_with_functions(
    ir: *const shadewire_ir,
    functions: *const *const shadewire_ir,
    function_count: usize,
    target: shadewire_target,
    options: *const shadewire_compile_options,
    out: *mut *mut shadewire_compiled,
    error: *mut *mut shadewire_error,
) -> shadewire_status {
    unsafe {
        guarded(
            error,
            AssertUnwindSafe(|| {
                if out.is_null() {
                    return Err(CapiError::Argument("out is NULL".to_string()));
                }
                let ir = borrow_ir(ir)?;
                let handles: &[*const shadewire_ir] = match (functions.is_null(), function_count) {
                    (_, 0) => &[],
                    (true, n) => {
                        return Err(CapiError::Argument(format!("functions is NULL but function_count is {n}")));
                    }
                    (false, n) => std::slice::from_raw_parts(functions, n),
                };
                let mut dags = Vec::with_capacity(handles.len());
                for (i, handle) in handles.iter().enumerate() {
                    let function =
                        borrow_ir(*handle).map_err(|_| CapiError::Argument(format!("function {i} is NULL")))?;
                    dags.push(function.dag.clone());
                }
                let target = backend(target)?;
                let options = read_compile(options)?;
                *out = Box::into_raw(Box::new(build(&ir.dag, &dags, &ir.source, &options, target)?));
                Ok(())
            }),
        )
    }
}

/// The number of functions compiled into `c`'s code (`shadewire_compile_with_functions`); 0 when `c` is NULL.
///
/// # Safety
/// `c` must be NULL or a live handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shadewire_compiled_function_count(c: *const shadewire_compiled) -> usize {
    unsafe { c.as_ref() }.map_or(0, |c| c.function_json.len())
}

/// The reflection of function `index` of `c`, in the order given to `shadewire_compile_with_functions`, as
/// pretty-printed JSON valid until `c` is freed; see `shadewire_compiled_code` for `len`. NULL (and 0) when `c` is
/// NULL or `index` out of range.
///
/// # Safety
/// As `shadewire_compiled_code`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shadewire_compiled_function_reflection_json(
    c: *const shadewire_compiled,
    index: usize,
    len: *mut usize,
) -> *const c_char {
    match unsafe { c.as_ref() }.and_then(|c| c.function_json.get(index)) {
        Some(text) => unsafe { out_str(text, len) },
        None => unsafe { null_str(len) },
    }
}

/// The language of the code: "wgsl", "glsl" (GLSL ES too), "hlsl", "msl" or "mdl"; static. NULL when `c` is NULL.
///
/// # Safety
/// `c` must be NULL or a live handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shadewire_compiled_language(c: *const shadewire_compiled) -> *const c_char {
    match unsafe { c.as_ref() } {
        Some(handle) => handle.language.as_ptr(),
        None => std::ptr::null(),
    }
}

/// The generated code, valid until `c` is freed; writes its byte length to `len` when non-null. NULL when `c` is
/// NULL.
///
/// # Safety
/// `c` must be NULL or a live handle; `len` NULL or valid for writing a `size_t`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shadewire_compiled_code(c: *const shadewire_compiled, len: *mut usize) -> *const c_char {
    unsafe { text_of(c, len, |c| &c.code) }
}

/// The opacity module, valid until `c` is freed: `shadewire_eval_opacity()` and `shadewire_eval_coverage()` alone,
/// calling only the host functions the reflection's `contract.opacity_module.host_functions` lists, for a host's
/// depth, pick and shadow passes (see the README's Host contract). See `shadewire_compiled_code` for `len`. NULL
/// (and 0) when `c` is NULL or its language writes none (MDL).
///
/// # Safety
/// As `shadewire_compiled_code`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shadewire_compiled_opacity_code(
    c: *const shadewire_compiled,
    len: *mut usize,
) -> *const c_char {
    match unsafe { c.as_ref() }.and_then(|c| c.opacity_code.as_ref()) {
        Some(text) => unsafe { out_str(text, len) },
        None => unsafe { null_str(len) },
    }
}

/// The reflection as pretty-printed JSON (bindings, uniforms with offsets and defaults, textures, the host functions
/// the code calls, each field's kind, the closure tree of a `surface` material), valid until `c` is freed; see
/// `shadewire_compiled_code` for `len`.
///
/// # Safety
/// As `shadewire_compiled_code`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shadewire_compiled_reflection_json(
    c: *const shadewire_compiled,
    len: *mut usize,
) -> *const c_char {
    unsafe { text_of(c, len, |c| &c.reflection_json) }
}

/// A text dump of the optimized IR, built on first call and valid until `c` is freed; see
/// `shadewire_compiled_code` for `len`, which is 0 on failure. NULL when `c` is NULL or building the dump failed.
///
/// # Safety
/// As `shadewire_compiled_code`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shadewire_compiled_ir_dump(c: *const shadewire_compiled, len: *mut usize) -> *const c_char {
    match unsafe { c.as_ref() } {
        Some(handle) => unsafe { cached_out(&handle.dump, || handle.compiled.dag.dump(), len) },
        None => unsafe { null_str(len) },
    }
}

/// The name of the struct `shadewire_eval_surface` returns (for example "StandardSurface"), or a function's result
/// struct (`<node>_out`), valid until `c` is freed; NULL when `c` is NULL.
///
/// # Safety
/// `c` must be NULL or a live handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shadewire_compiled_model_struct(c: *const shadewire_compiled) -> *const c_char {
    unsafe { text_of(c, std::ptr::null_mut(), |c| &c.model_struct) }
}

/// Frees `c`; NULL is allowed.
///
/// # Safety
/// `c` must be NULL or a handle from this library not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shadewire_compiled_free(c: *mut shadewire_compiled) {
    if !c.is_null() {
        drop(unsafe { Box::from_raw(c) });
    }
}

/// The text `pick` selects from `c`, with its length written to `len`; NULL (and `len` 0) when `c` is NULL.
///
/// # Safety
/// `c` must be NULL or a live handle; `len` NULL or valid for writing a `size_t`.
unsafe fn text_of(
    c: *const shadewire_compiled,
    len: *mut usize,
    pick: impl for<'a> FnOnce(&'a shadewire_compiled) -> &'a CString,
) -> *const c_char {
    match unsafe { c.as_ref() } {
        Some(handle) => unsafe { out_str(pick(handle), len) },
        None => unsafe { null_str(len) },
    }
}
