//! The steps every back end shares: optimize (when asked), reflect, build the material's tree; the back end
//! prints it.

use super::ast::Module;
use super::compile_options::CompileOptions;
use super::material::{MaterialOptions, material, opacity_material};
use crate::optimize::optimize;
use crate::{BindingOptions, Dag, Error, Reflection, SourceInfo, reflect};

/// A compiled material: the generated code in the back end's language, what a host must bind, and the DAG the
/// code was generated from (optimized when `CompileOptions::optimize`).
#[derive(Clone, Debug)]
pub struct Compiled {
    pub code: String,
    /// For a library back end (WGSL, GLSL, HLSL, MSL): the module a host's depth, pick and shadow passes compile
    /// instead of `code`, holding `shadewire_eval_opacity()` and `shadewire_eval_coverage()` and calling only
    /// `reflection.contract.opacity_module.host_functions` (see `material::opacity_material`). `None` for the
    /// others.
    pub opacity_code: Option<String>,
    pub reflection: Reflection,
    pub dag: Dag,
}

/// Optimizes (when asked), reflects and builds the material's tree.
pub fn lower(dag: &Dag, source: &SourceInfo, options: &CompileOptions) -> Result<(Module, Reflection, Dag), Error> {
    let dag = if options.optimize { optimize(dag) } else { dag.clone() };
    let bindings = BindingOptions {
        group: options.group,
        first_binding: options.first_binding,
        reserve_uniform_binding: options.reserve_uniform_binding,
    };
    let mut reflection = reflect(&dag, &bindings, source)?;
    if options.host_derivatives {
        super::material::derivative::reflect(&dag, &mut reflection);
    }
    Ok((material(&dag, &reflection, &material_options(options)), reflection, dag))
}

fn material_options(options: &CompileOptions) -> MaterialOptions {
    MaterialOptions {
        flip_v: options.flip_v,
        implicit_derivatives: options.implicit_derivatives,
        host_derivatives: options.host_derivatives,
    }
}

/// [`lower`], then `print` the tree and the opacity tree (`material::opacity_material`).
pub fn compile_with(
    dag: &Dag,
    source: &SourceInfo,
    options: &CompileOptions,
    print: impl Fn(&Module, &Reflection) -> String,
) -> Result<Compiled, Error> {
    let (module, reflection, dag) = lower(dag, source, options)?;
    let opacity = opacity_material(&dag, &reflection, &material_options(options));
    Ok(Compiled {
        code: print(&module, &reflection),
        opacity_code: Some(print(&opacity, &reflection)),
        reflection,
        dag,
    })
}
