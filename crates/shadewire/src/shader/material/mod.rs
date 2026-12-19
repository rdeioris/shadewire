//! The material's code as a tree: the model struct, the uniform block and textures, the host functions it calls,
//! the support library items it needs, `shadewire_eval_surface()`, `shadewire_eval_opacity()`,
//! `shadewire_eval_coverage()` and, with a closure tree, the functions evaluating it.

pub mod closure;
pub mod derivative;
mod gates;
pub mod nodes;
pub mod ops;
pub mod values;

use crate::reflection::HostReturn;
use crate::reflection::contract::{self, EVAL_COVERAGE, EVAL_OPACITY, EVAL_SURFACE};
use crate::shader::ast::*;
use crate::shader::library;
use crate::shader::names::{UniformNames, ident, param_names, struct_name};
use crate::{Dag, NodeId, NodeKind, Reflection, StubDecl};
use nodes::{ResourceNames, node_lets, pure, subset_lets};
use values::{cast, node};

/// How the material's code samples and differentiates.
#[derive(Clone, Debug, PartialEq)]
pub struct MaterialOptions {
    /// Textures are uploaded top row first, MaterialX texcoords have V up: flip V when sampling.
    pub flip_v: bool,
    /// Sample with implicit derivatives and differentiate (`dpdx`), which only a fragment stage may. Off, plain
    /// samples read mip level 0 and derivatives are zero, so the code also runs in a compute stage.
    pub implicit_derivatives: bool,
    /// Carry derivatives through the graph from the host's (`derivative`), sample with explicit gradients and
    /// answer `dpdx` with them. Overrides `implicit_derivatives`.
    pub host_derivatives: bool,
}

impl Default for MaterialOptions {
    fn default() -> Self {
        MaterialOptions { flip_v: true, implicit_derivatives: true, host_derivatives: false }
    }
}

/// The struct `shadewire_eval_surface` returns: one member per surface field.
pub fn model_struct(dag: &Dag) -> Struct {
    Struct {
        name: struct_name(&dag.surface.model),
        members: dag.surface.fields.iter().map(|f| (ident(&f.name), Ty::of(f.ty))).collect(),
        layout: None,
    }
}

/// The uniform struct and its resource, empty when no uniform is live. Booleans are stored as u32.
pub fn uniform_items(reflection: &Reflection) -> Vec<Item> {
    let Some(binding) = reflection.uniform_binding else {
        return Vec::new();
    };
    let resources = ResourceNames::of_reflection(reflection);
    let names = UniformNames::new(reflection);
    let members = reflection
        .uniforms
        .iter()
        .enumerate()
        .map(|(i, u)| (names.member(i).to_string(), if u.ty == crate::Type::Boolean { Ty::U32 } else { Ty::of(u.ty) }))
        .collect();
    let offsets = reflection.uniforms.iter().map(|u| u.offset).collect();
    vec![
        Item::Struct(Struct {
            name: resources.uniform_struct(),
            members,
            layout: Some((offsets, reflection.uniform_block_size)),
        }),
        Item::Resource(Resource {
            name: resources.uniforms(),
            kind: ResourceKind::Uniform(resources.uniform_struct()),
            group: reflection.group,
            binding,
        }),
    ]
}

/// One texture and one sampler per live texture, named by the Dag texture index.
pub fn texture_items(reflection: &Reflection) -> Vec<Item> {
    let mut out = Vec::new();
    let names = ResourceNames::of_reflection(reflection);
    for t in &reflection.textures {
        let resource = |name, kind, binding| Item::Resource(Resource { name, kind, group: reflection.group, binding });
        out.push(resource(names.texture(t.index), ResourceKind::Texture2d, t.binding));
        out.push(resource(names.sampler(t.index), ResourceKind::Sampler, t.sampler_binding));
    }
    out
}

/// The host functions the code calls, as reflection lists them: the context reads, the geomprops, the
/// transforms and the stubs.
pub fn host_functions(reflection: &Reflection) -> Vec<Function> {
    contract::host_functions(reflection)
        .into_iter()
        .map(|f| Function {
            name: f.name,
            params: f
                .params
                .into_iter()
                .map(|p| (p.name, Ty::of(p.ty)))
                .chain(f.textures.into_iter().flat_map(|t| {
                    let sampler = format!("{t}_sampler");
                    [(t, Ty::Texture2d), (sampler, Ty::Sampler)]
                }))
                .collect(),
            ret: match f.returns {
                HostReturn::Value(ty) => Ty::of(ty),
                HostReturn::Struct { name, .. } => Ty::Struct(name),
            },
            body: Vec::new(),
        })
        .collect()
}

/// The result struct of each stub reflection lists whose function `keep` accepts: `<name>_out`, a member per
/// output (then per output derivative, for a stub with derivatives), as the contract lists them.
pub fn stub_structs(reflection: &Reflection, keep: impl Fn(&str) -> bool) -> Vec<Item> {
    reflection
        .stubs
        .iter()
        .filter(|s| keep(&s.function))
        .map(|s| {
            let HostReturn::Struct { name, fields } = contract::stub_function(s).returns else {
                unreachable!("a stub returns a struct")
            };
            Item::Struct(Struct {
                name,
                members: fields.into_iter().map(|f| (f.name, Ty::of(f.ty))).collect(),
                layout: None,
            })
        })
        .collect()
}

/// `shadewire_eval_surface()`: the live nodes' lets, then the model struct in field order.
pub fn eval_surface(dag: &Dag, reflection: &Reflection, options: &MaterialOptions) -> Function {
    let model = Ty::Struct(struct_name(&dag.surface.model));
    let mut body = node_lets(dag, reflection, options);
    let fields =
        dag.surface.fields.iter().map(|f| cast(node(f.node, Ty::of(dag.node(f.node).ty)), &Ty::of(f.ty))).collect();
    body.push(Stmt::Return(Some(Expr::construct(model.clone(), fields))));
    Function { name: EVAL_SURFACE.into(), params: Vec::new(), ret: model, body }
}

/// `fn {name}() -> f32` over a DAG cut from the material's (`crate::opacity`): only its live nodes' lets.
fn eval_subset(sub: &Dag, reflection: &Reflection, options: &MaterialOptions, name: &str) -> Function {
    let mut body = subset_lets(sub, reflection, options);
    let field = &sub.surface.fields[0];
    body.push(Stmt::Return(Some(cast(node(field.node, Ty::of(sub.node(field.node).ty)), &Ty::F32))));
    Function { name: name.into(), params: Vec::new(), ret: Ty::F32, body }
}

/// `shadewire_eval_opacity()`: the material's opacity (`crate::opacity::opacity_dag`) and nothing else, for a
/// host's depth, pick and shadow passes.
pub fn eval_opacity(dag: &Dag, reflection: &Reflection, options: &MaterialOptions) -> Function {
    eval_subset(&crate::opacity::opacity_dag(dag), reflection, options, EVAL_OPACITY)
}

/// `shadewire_eval_coverage()`: the coverage a hashed transparency draws the material with
/// (`crate::opacity::coverage_dag`).
pub fn eval_coverage(dag: &Dag, reflection: &Reflection, options: &MaterialOptions) -> Function {
    eval_subset(&crate::opacity::coverage_dag(dag), reflection, options, EVAL_COVERAGE)
}

/// What a host's depth, pick and shadow passes compile: `shadewire_eval_opacity()` and `shadewire_eval_coverage()`
/// with only the resources, tables, host function declarations and library items they read, so the host defines
/// only `contract.opacity_module.host_functions`. Resources keep the material's bindings.
pub fn opacity_material(dag: &Dag, reflection: &Reflection, options: &MaterialOptions) -> Module {
    let subs = [crate::opacity::opacity_dag(dag), crate::opacity::coverage_dag(dag)];
    let contract = &reflection.contract;
    let depends = [&contract.opacity.depends, &contract.coverage.depends];
    let mut items = Vec::new();
    if depends.iter().any(|d| !d.uniforms.is_empty()) {
        items.extend(uniform_items(reflection));
    }
    let textures = Reflection {
        textures: reflection
            .textures
            .iter()
            .filter(|t| depends.iter().any(|d| d.textures.contains(&t.index)))
            .cloned()
            .collect(),
        ..reflection.clone()
    };
    items.extend(texture_items(&textures));
    let mut tables = nodes::table_items(&subs[0]);
    for t in nodes::table_items(&subs[1]) {
        if !tables.contains(&t) {
            tables.push(t);
        }
    }
    items.extend(tables);
    let needed = &contract.opacity_module.host_functions;
    items.extend(stub_structs(reflection, |f| needed.iter().any(|n| n == f)));
    items.extend(host_functions(reflection).into_iter().filter(|f| needed.contains(&f.name)).map(Item::Extern));
    let files: Vec<&str> = subs.iter().flat_map(library::names_for).collect();
    for file in library::FILES.into_iter().filter(|f| files.contains(f)) {
        items.extend(library::module(file).items.iter().cloned());
    }
    items.push(Item::Function(eval_subset(&subs[0], reflection, options, EVAL_OPACITY)));
    items.push(Item::Function(eval_subset(&subs[1], reflection, options, EVAL_COVERAGE)));
    Module { items }
}

/// The whole material: structs, resources, host function declarations, library items, `shadewire_eval_surface`
/// and the closure functions, in an order every back end can print as is (declarations before use).
pub fn material(dag: &Dag, reflection: &Reflection, options: &MaterialOptions) -> Module {
    let mut items = vec![Item::Struct(model_struct(dag))];
    items.extend(uniform_items(reflection));
    items.extend(texture_items(reflection));
    items.extend(nodes::table_items(dag));
    items.extend(stub_structs(reflection, |_| true));
    items.extend(host_functions(reflection).into_iter().map(Item::Extern));
    items.extend(library::items_for(dag));
    items.push(Item::Function(eval_surface(dag, reflection, options)));
    items.push(Item::Function(eval_opacity(dag, reflection, options)));
    items.push(Item::Function(eval_coverage(dag, reflection, options)));
    items.extend(closure::closure_items(dag));
    items.extend(closure::ambient_items(dag));
    Module { items }
}

/// A function's result struct, the same as a stub of its nodedef: `<name>_out`, a member per output.
pub fn signature_struct(signature: &StubDecl) -> Struct {
    Struct {
        name: signature.struct_name(),
        members: signature.outputs.iter().map(|(name, ty, _)| (ident(name), Ty::of(*ty))).collect(),
        layout: None,
    }
}

/// `shadewire_fn_<name>(inputs) -> <name>_out` of a function's DAG (`Dag::signature`): the live nodes' lets, then
/// the result struct in output order.
///
/// # Panics
/// When `dag` is not a function.
pub fn function(dag: &Dag, reflection: &Reflection, options: &MaterialOptions) -> Function {
    let signature = dag.signature.as_ref().expect("a function's DAG has a signature");
    let result = Ty::Struct(signature.struct_name());
    let mut body = node_lets(dag, reflection, options);
    let fields = dag
        .surface
        .fields
        .iter()
        .zip(&signature.outputs)
        .map(|(f, (_, ty, _))| cast(node(f.node, Ty::of(dag.node(f.node).ty)), &Ty::of(*ty)))
        .collect();
    body.push(Stmt::Return(Some(Expr::construct(result.clone(), fields))));
    let names = param_names(signature.inputs.iter().map(|i| i.0.as_str()));
    let params = names.into_iter().zip(&signature.inputs).map(|(name, (_, ty))| (name, Ty::of(*ty))).collect();
    Function { name: signature.implementation_name(), params, ret: result, body }
}

/// A function's items in declaration order: its result struct, its resources (named by `ResourceNames`), tables,
/// the structs of the stubs it calls, its host function declarations, the library items it needs and the function.
pub fn function_items(dag: &Dag, reflection: &Reflection, options: &MaterialOptions) -> Vec<Item> {
    let signature = dag.signature.as_ref().expect("a function's DAG has a signature");
    let mut items = vec![Item::Struct(signature_struct(signature))];
    items.extend(uniform_items(reflection));
    items.extend(texture_items(reflection));
    items.extend(nodes::table_items(dag));
    items.extend(stub_structs(reflection, |_| true));
    items.extend(host_functions(reflection).into_iter().map(Item::Extern));
    items.extend(library::items_for(dag));
    items.push(Item::Function(function(dag, reflection, options)));
    items
}

/// Appends `items` to `module`, skipping each that `module` already has (a struct, host function declaration or
/// library item two functions, or a function and the material, share). Two different items of one name are an
/// error: two declarations of one nodedef that disagree, or two functions of one name.
pub fn append_items(module: &mut Module, items: Vec<Item>) -> Result<(), String> {
    fn item_name(item: &Item) -> Option<&str> {
        match item {
            Item::Comment(_) => None,
            Item::Struct(s) => Some(&s.name),
            Item::Const { name, .. } | Item::Table { name, .. } => Some(name),
            Item::Resource(r) => Some(&r.name),
            Item::Extern(f) | Item::Function(f) => Some(&f.name),
        }
    }
    for item in items {
        if module.items.contains(&item) {
            continue;
        }
        if let Some(name) = item_name(&item)
            && module.items.iter().any(|i| item_name(i) == Some(name))
        {
            return Err(format!("{name} is declared twice, differently"));
        }
        module.items.push(item);
    }
    Ok(())
}

/// The module of a function alone (`function_items`).
pub fn function_module(dag: &Dag, reflection: &Reflection, options: &MaterialOptions) -> Module {
    Module { items: function_items(dag, reflection, options) }
}

/// `fn {name}() -> vec4<f32>` computing one node's derivative along x (`derivative`) from constants, widened to
/// vec4 with 0 fill, when the constants `seeds` have the derivatives given and every other constant none: for the
/// GPU derivative test, against finite differences of the interpreter.
///
/// # Panics
/// On uniforms, context reads and samples.
pub fn derivative_probe(dag: &Dag, target: NodeId, seeds: &[(NodeId, crate::Value)], name: &str) -> Function {
    use derivative::{Axis, derivative, differentiable};
    let mut needed = vec![false; dag.nodes.len()];
    let mut stack = vec![target];
    while let Some(id) = stack.pop() {
        if !needed[id.index()] {
            needed[id.index()] = true;
            stack.extend(dag.args(id));
        }
    }
    // Every needed op of a differentiable type and every seed carries a derivative.
    let carried: Vec<bool> = dag
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| {
            needed[i]
                && differentiable(n.ty)
                && (matches!(n.kind, NodeKind::Op { .. }) || seeds.iter().any(|(s, _)| s.index() == i))
        })
        .collect();
    let mut body = Vec::new();
    for (i, n) in dag.nodes.iter().enumerate().filter(|(i, _)| needed[*i]) {
        if !matches!(n.kind, NodeKind::Const(_) | NodeKind::Op { .. }) {
            panic!("derivative probe {name}: node {i} reads host data ({:?})", n.kind);
        }
        let id = NodeId(i as u32);
        let ty = Ty::of(n.ty);
        body.push(Stmt::Let { name: format!("n{i}"), ty: ty.clone(), value: Some(pure(dag, id)), mutable: false });
        if carried[i] {
            let value = match seeds.iter().find(|(s, _)| *s == id) {
                Some((_, d)) => cast(values::literal(d), &ty),
                None => derivative(dag, None, &carried, id, Axis::X),
            };
            body.push(Stmt::Let { name: format!("n{i}_dx"), ty, value: Some(value), mutable: false });
        }
    }
    let value = if carried[target.index()] {
        Expr::name(format!("n{}_dx", target.0), Ty::of(dag.node(target).ty))
    } else {
        Expr::f32(0.0)
    };
    let zero = || Expr::f32(0.0);
    let widened = match value.ty.width() {
        Some(1) => Expr::construct(Ty::vec(4), vec![cast(value, &Ty::F32), zero(), zero(), zero()]),
        Some(2) => Expr::construct(Ty::vec(4), vec![value, zero(), zero()]),
        Some(3) => Expr::construct(Ty::vec(4), vec![value, zero()]),
        _ => value,
    };
    body.push(Stmt::Return(Some(widened)));
    Function { name: name.into(), params: Vec::new(), ret: Ty::vec(4), body }
}

/// `fn {name}() -> vec4<f32>` computing one node from constants, widened to vec4 with 0 fill: for the GPU parity
/// test.
///
/// # Panics
/// On uniforms, context reads and samples.
pub fn probe(dag: &Dag, target: NodeId, name: &str) -> Function {
    let mut needed = vec![false; dag.nodes.len()];
    let mut stack = vec![target];
    while let Some(id) = stack.pop() {
        if !needed[id.index()] {
            needed[id.index()] = true;
            stack.extend(dag.args(id));
        }
    }
    let mut body = Vec::new();
    for (i, n) in dag.nodes.iter().enumerate().filter(|(i, _)| needed[*i]) {
        if !matches!(n.kind, NodeKind::Const(_) | NodeKind::Op { .. }) {
            panic!("probe {name}: node {i} reads host data ({:?})", n.kind);
        }
        let id = NodeId(i as u32);
        body.push(Stmt::Let { name: format!("n{i}"), ty: Ty::of(n.ty), value: Some(pure(dag, id)), mutable: false });
    }
    let value = node(target, Ty::of(dag.node(target).ty));
    let zero = || Expr::f32(0.0);
    let widened = match value.ty.width() {
        Some(1) => Expr::construct(Ty::vec(4), vec![cast(value, &Ty::F32), zero(), zero(), zero()]),
        Some(2) => Expr::construct(Ty::vec(4), vec![value, zero(), zero()]),
        Some(3) => Expr::construct(Ty::vec(4), vec![value, zero()]),
        _ => value,
    };
    body.push(Stmt::Return(Some(widened)));
    Function { name: name.into(), params: Vec::new(), ret: Ty::vec(4), body }
}
