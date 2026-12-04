//! Checking generated WGSL with naga: the code, stub definitions of every host function the reflection lists, and
//! a fragment entry calling everything a host may, so naga also checks the stage rules of implicit-derivative
//! sampling. For tests (feature `validate`).

use shadewire::Reflection;
use shadewire::shader::Ty;
use shadewire::shader::fixtures::host_stub_text;
use shadewire::shader::print::Syntax;

use crate::Wgsl;

/// Parses and validates a whole module (all flags, all capabilities).
pub fn naga(text: &str) -> Result<(), String> {
    let module = naga::front::wgsl::parse_str(text).map_err(|e| e.emit_to_string(text))?;
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
        .validate(&module)
        .map_err(|e| format!("{e:?}"))?;
    Ok(())
}

/// `code` completed with stub host functions and a fragment entry, as one module.
pub fn whole_shader(code: &str, reflection: &Reflection) -> String {
    let stubs = host_stub_text(&Wgsl, reflection);
    let z = Wgsl.ty(&Ty::vec(3));
    let calls = if code.contains("fn shadewire_eval_bsdf(") {
        format!(
            "let s = shadewire_eval_surface(); let z = {z}(0.0, 0.0, 1.0); _ = shadewire_eval_bsdf(s, z, z, z); \
             _ = shadewire_eval_albedo(s, z, z); _ = shadewire_eval_emission(s, z, z); _ = shadewire_eval_ambient(s, z, z);"
        )
    } else {
        "_ = shadewire_eval_surface();".into()
    };
    // Every material has the opacity entry points; a hand-written test module may not.
    let calls = if code.contains("fn shadewire_eval_opacity(") {
        format!("{calls} _ = shadewire_eval_opacity(); _ = shadewire_eval_coverage();")
    } else {
        calls
    };
    format!(
        "{stubs}\n{code}\n@fragment\nfn shadewire_test_fragment() -> @location(0) vec4<f32> {{\n    {calls}\n    return vec4<f32>(0.0);\n}}\n"
    )
}

/// `opacity_code` (`Compiled::opacity_code`) completed with stubs of only the host functions the contract lists for
/// it and a fragment entry calling both its functions, as a depth or shadow pass would.
pub fn opacity_shader(opacity_code: &str, reflection: &Reflection) -> String {
    let needed = &reflection.contract.opacity_module.host_functions;
    let stubs: Vec<_> = shadewire::shader::fixtures::host_stubs(reflection)
        .into_iter()
        .filter(|item| matches!(item, shadewire::shader::Item::Function(f) if needed.contains(&f.name)))
        .collect();
    let stubs = crate::print(&shadewire::shader::Module { items: stubs });
    format!(
        "{stubs}
{opacity_code}
@fragment
fn shadewire_test_depth() -> @location(0) vec4<f32> {{
             return vec4<f32>(shadewire_eval_opacity(), shadewire_eval_coverage(), 0.0, 1.0);
}}
"
    )
}

/// Validates `opacity_code` completed by [`opacity_shader`].
pub fn check_opacity(opacity_code: &str, reflection: &Reflection) -> Result<(), String> {
    naga(&opacity_shader(opacity_code, reflection))
}

/// Validates `code` completed by [`whole_shader`].
pub fn check(code: &str, reflection: &Reflection) -> Result<(), String> {
    naga(&whole_shader(code, reflection))
}
