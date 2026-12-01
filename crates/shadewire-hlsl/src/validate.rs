//! Checking generated HLSL with dxc: the library alone as a DXIL library (its host functions external), and
//! completed with stub host functions and a pixel shader entry.

use shadewire::shader::fixtures::{host_stub_text, run_tool};
use shadewire::{Reflection, model_struct_name};

use crate::Hlsl;

/// `code` completed with stub host functions and a pixel shader `main`.
pub fn whole_shader(code: &str, reflection: &Reflection) -> String {
    shader_with_entry(code, reflection, "float4 main() : SV_Target", "return float4(0.0, 0.0, 0.0, 0.0);")
}

/// `code` completed with stub host functions and a compute shader `main`.
pub fn whole_compute_shader(code: &str, reflection: &Reflection) -> String {
    shader_with_entry(code, reflection, "[numthreads(1, 1, 1)]\nvoid main()", "return;")
}

fn shader_with_entry(code: &str, reflection: &Reflection, signature: &str, ret: &str) -> String {
    let model = model_struct_name(&reflection.model);
    let mut calls = format!("    {model} s = shadewire_eval_surface();\n");
    if code.contains("shadewire_eval_bsdf(") {
        calls.push_str(
            "    float3 n = float3(0.0, 0.0, 1.0);\n    ShadewireBsdf b = shadewire_eval_bsdf(s, n, n, n);\n    \
             float3 a = shadewire_eval_albedo(s, n, n);\n    float3 e = shadewire_eval_emission(s, n, n);\n    \
             ShadewireAmbient m = shadewire_eval_ambient(s, n, n);\n",
        );
    }
    format!(
        "{code}{}\n{signature} {{\n{calls}    {ret}\n}}\n",
        host_stub_text(&Hlsl::default(), reflection)
    )
}

/// Compiles `text` with dxc and `args`: `Ok(false)` when dxc is not installed.
fn dxc(name: &str, text: &str, args: &[&str]) -> Result<bool, String> {
    let output = format!("{{dir}}/{name}.dxil");
    run_tool("dxc", &format!("{name}.hlsl"), text, args, &["-Fo", &output])
}

/// Checks `code` as a library (HLSL 2021) and, completed by [`whole_shader`], as a pixel shader in HLSL 2018 and
/// 2021; `Ok(false)` when dxc is not installed.
pub fn check(name: &str, code: &str, reflection: &Reflection) -> Result<bool, String> {
    if !dxc(&format!("{name}_lib"), code, &["-T", "lib_6_3", "-HV", "2021"])? {
        return Ok(false);
    }
    let whole = whole_shader(code, reflection);
    for hv in ["2018", "2021"] {
        dxc(&format!("{name}_ps{hv}"), &whole, &["-T", "ps_6_0", "-E", "main", "-HV", hv])?;
    }
    Ok(true)
}

/// [`check`], and in a compute shader (`cs_6_6`) too: for code without implicit derivatives (that is without
/// `implicit_derivatives`, or with host derivatives), which has no `ddx`, `ddy` or implicit-gradient `Sample` to
/// need a pixel shader. dxc itself accepts those in `cs_6_6`, so the callers assert their absence in the text.
/// `Ok(false)` when dxc is not installed.
pub fn check_with_compute(name: &str, code: &str, reflection: &Reflection) -> Result<bool, String> {
    if !check(name, code, reflection)? {
        return Ok(false);
    }
    dxc(&format!("{name}_cs"), &whole_compute_shader(code, reflection), &["-T", "cs_6_6", "-E", "main", "-HV", "2021"])
}
