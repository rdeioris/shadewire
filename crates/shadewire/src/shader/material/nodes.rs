//! One `let n{i}: T = ...;` per live node: constants and ops, uniform reads, host reads, texture samples and stub
//! outputs.

use std::collections::HashMap;

use super::MaterialOptions;
use super::derivative::{Axis, cone, derivative, differentiable, dnode};
use super::ops::op;
use super::values::*;
use crate::reflection::TextureReflection;
use crate::reflection::live::live_nodes;
use crate::shader::ast::*;
use crate::shader::names::{UniformNames, ident, param_names};
use crate::{AddressMode, ContextRead, Dag, NodeId, NodeKind, Op, Reflection, Value};

/// The material's uniform block variable and struct.
pub const UNIFORMS: &str = "shadewire_u";
pub const UNIFORM_STRUCT: &str = "MaterialUniforms";

pub fn texture_name(index: usize) -> String {
    format!("shadewire_t{index}")
}

pub fn sampler_name(index: usize) -> String {
    format!("shadewire_s{index}")
}

pub fn table_name(index: usize) -> String {
    format!("shadewire_l{index}")
}

/// The names of a module's uniform block, textures, samplers and tables: a material's (`shadewire_u` of struct
/// `MaterialUniforms`, `shadewire_t0`, `shadewire_s0`, `shadewire_l0`) or a function's own
/// (`shadewire_fn_<name>_u` of struct `shadewire_fn_<name>_Uniforms`, `shadewire_fn_<name>_t0`, ...), so functions
/// compile into a material's module beside its resources.
#[derive(Clone, Debug, PartialEq)]
pub struct ResourceNames {
    prefix: Option<String>,
}

impl ResourceNames {
    /// The names `dag`'s code uses: its function's when it is one (`Dag::signature`), else the material's.
    pub fn of(dag: &Dag) -> ResourceNames {
        ResourceNames { prefix: dag.signature.as_ref().map(|s| format!("{}_", s.implementation_name())) }
    }

    /// The names the code of the function `reflection` describes uses, or the material's.
    pub fn of_reflection(reflection: &Reflection) -> ResourceNames {
        ResourceNames { prefix: reflection.function.as_ref().map(|f| format!("{}_", f.function)) }
    }

    pub fn uniforms(&self) -> String {
        self.prefix.as_ref().map_or_else(|| UNIFORMS.to_string(), |p| format!("{p}u"))
    }

    pub fn uniform_struct(&self) -> String {
        self.prefix.as_ref().map_or_else(|| UNIFORM_STRUCT.to_string(), |p| format!("{p}Uniforms"))
    }

    pub fn texture(&self, index: usize) -> String {
        self.prefix.as_ref().map_or_else(|| texture_name(index), |p| format!("{p}t{index}"))
    }

    pub fn sampler(&self, index: usize) -> String {
        self.prefix.as_ref().map_or_else(|| sampler_name(index), |p| format!("{p}s{index}"))
    }

    pub fn table(&self, index: usize) -> String {
        self.prefix.as_ref().map_or_else(|| table_name(index), |p| format!("{p}l{index}"))
    }
}

/// The local holding the result of the stub call node `index` makes (the first live node of its `(stub, args)`).
pub fn stub_call_name(index: usize) -> String {
    format!("n{index}_call")
}

fn stub_of(kind: &NodeKind) -> usize {
    match kind {
        NodeKind::Stub { stub, .. } => *stub,
        _ => unreachable!("a stub read"),
    }
}

/// `table[clamp(index, 0, len - 1)]`: a table read at a run-time index, of the table's element type. A float
/// index is truncated toward zero, as the interpreter does.
pub fn lookup(dag: &Dag, table: usize, index: Expr) -> Expr {
    let t = &dag.tables[table];
    let elem = Ty::of(t.ty);
    let index = if index.ty == Ty::I32 { index } else { Expr::new(ExprKind::Convert(Box::new(index)), Ty::I32) };
    let last = Expr::i32(t.values.len().saturating_sub(1) as i32);
    let clamped = Expr::builtin(Builtin::Clamp, vec![index, Expr::i32(0), last], Ty::I32);
    Expr::name(ResourceNames::of(dag).table(table), Ty::Array(Box::new(elem), t.values.len() as u32)).index(clamped)
}

/// One module table per table a live lookup reads, in table order.
pub fn table_items(dag: &Dag) -> Vec<Item> {
    let live = live_nodes(dag);
    let mut used = vec![false; dag.tables.len()];
    for (i, n) in dag.nodes.iter().enumerate() {
        if let NodeKind::Lookup { table, .. } = n.kind
            && live[i]
        {
            used[table] = true;
        }
    }
    dag.tables
        .iter()
        .enumerate()
        .filter(|(i, _)| used[*i])
        .map(|(i, t)| Item::Table {
            name: ResourceNames::of(dag).table(i),
            elem: Ty::of(t.ty),
            values: t.values.iter().map(|v| cast(literal(v), &Ty::of(t.ty))).collect(),
        })
        .collect()
}

/// One `let` per live node, in node order but for what weights of zero skip (`gates`). Live uniforms are numbered in node order, exactly as reflection lists
/// them.
pub fn node_lets(dag: &Dag, reflection: &Reflection, options: &MaterialOptions) -> Vec<Stmt> {
    let members = UniformNames::new(reflection);
    let mut uniform_index = 0;
    lets(dag, reflection, options, &mut |_| {
        uniform_index += 1;
        members.member(uniform_index - 1).to_string()
    })
}

/// [`node_lets`] for a DAG cut from the material's (`crate::opacity`), whose uniforms are a subset of those
/// `reflection` lists: each reads the block member of the first reflected uniform of its name.
pub fn subset_lets(dag: &Dag, reflection: &Reflection, options: &MaterialOptions) -> Vec<Stmt> {
    let members = UniformNames::new(reflection);
    lets(dag, reflection, options, &mut |name| {
        let index = reflection.uniforms.iter().position(|u| u.name == name).expect("the material reflects the uniform");
        members.member(index).to_string()
    })
}

fn lets(
    dag: &Dag,
    reflection: &Reflection,
    options: &MaterialOptions,
    member_of: &mut dyn FnMut(&str) -> String,
) -> Vec<Stmt> {
    let live = live_nodes(dag);
    let carried = if options.host_derivatives { cone(dag, &live) } else { vec![false; dag.nodes.len()] };
    let names = ResourceNames::of(dag);
    let params = dag.signature.as_ref().map(|s| param_names(s.inputs.iter().map(|i| i.0.as_str())));
    let mut nodes = vec![Vec::new(); dag.nodes.len()];
    // The first live node of each `(stub, args, textures)`, which makes the call every output read of it shares.
    let mut calls: HashMap<(usize, &[NodeId], &[usize]), usize> = HashMap::new();
    for (i, n) in dag.nodes.iter().enumerate() {
        if !live[i] {
            continue;
        }
        let id = NodeId(i as u32);
        let ty = Ty::of(n.ty);
        // For a stub output: the call's local and the output, which its derivatives read too.
        let mut stub_read: Option<(Expr, usize)> = None;
        let value = match &n.kind {
            NodeKind::Uniform { name, .. } => {
                let member = member_of(name);
                let block = Expr::name(names.uniforms(), Ty::Struct(names.uniform_struct()));
                // Booleans are stored as u32.
                if ty == Ty::BOOL {
                    bin(BinaryOp::Ne, block.member(member, Ty::U32), Expr::u32(0))
                } else {
                    block.member(member, ty.clone())
                }
            }
            NodeKind::Context(read) => {
                let call = Expr::call(context_function(read, reflection), Vec::new(), Ty::of(read.ty()));
                cast(call, &ty)
            }
            NodeKind::Sample { texture, uv, default, grad } => {
                let t = reflection.textures.iter().find(|t| t.index == *texture).expect("live texture is reflected");
                let work = work_type(&ty);
                let fallback = cast(literal(default), &work);
                let uv_id = *uv;
                let uv = node(*uv, Ty::of(dag.node(*uv).ty));
                let mut grad =
                    grad.map(|[dx, dy]| (node(dx, Ty::of(dag.node(dx).ty)), node(dy, Ty::of(dag.node(dy).ty))));
                if grad.is_none() && options.host_derivatives {
                    grad = Some((dnode(dag, &carried, uv_id, Axis::X), dnode(dag, &carried, uv_id, Axis::Y)));
                }
                cast(sample(&names, t, uv, &work, fallback, grad, options), &ty)
            }
            NodeKind::Op { op: o @ (Op::Dpdx | Op::Dpdy), args } if options.host_derivatives => {
                let axis = if *o == Op::Dpdx { Axis::X } else { Axis::Y };
                cast(dnode(dag, &carried, args[0], axis), &work_type(&ty))
            }
            NodeKind::Op { op: Op::Dpdx | Op::Dpdy, .. } if !options.implicit_derivatives => {
                literal(&Value::zero(n.ty))
            }
            NodeKind::Lookup { table, index } => lookup(dag, *table, node(*index, Ty::of(dag.node(*index).ty))),
            NodeKind::Stub { stub, args, output, textures } => {
                let decl = &dag.stubs[*stub];
                let result = Ty::Struct(decl.struct_name());
                let first = *calls.entry((*stub, args.as_slice(), textures.as_slice())).or_insert(i);
                if first == i {
                    let mut values: Vec<Expr> = args
                        .iter()
                        .zip(&decl.inputs)
                        .map(|(a, (_, t))| cast(node(*a, Ty::of(dag.node(*a).ty)), &Ty::of(*t)))
                        .collect();
                    if decl.derivatives && options.host_derivatives {
                        for axis in [Axis::X, Axis::Y] {
                            for (a, (_, t)) in args.iter().zip(&decl.inputs).filter(|(_, (_, t))| differentiable(*t)) {
                                values.push(cast(dnode(dag, &carried, *a, axis), &Ty::of(*t)));
                            }
                        }
                    }
                    for t in textures {
                        values.push(Expr::name(names.texture(*t), Ty::Texture2d));
                        values.push(Expr::name(names.sampler(*t), Ty::Sampler));
                    }
                    let call = Expr::call(decl.function_name(), values, result.clone());
                    let name = stub_call_name(i);
                    nodes[i].push(Stmt::Let { name, ty: result.clone(), value: Some(call), mutable: false });
                }
                let (name, out_ty, _) = &decl.outputs[*output];
                let call = Expr::name(stub_call_name(first), result);
                stub_read = Some((call.clone(), *output));
                cast(call.member(ident(name), Ty::of(*out_ty)), &ty)
            }
            NodeKind::Param(index) => {
                let names = params.as_ref().expect("a param belongs to a function");
                let input = &dag.signature.as_ref().expect("a param belongs to a function").inputs[*index];
                cast(Expr::name(&names[*index], Ty::of(input.1)), &ty)
            }
            NodeKind::Const(_) | NodeKind::Op { .. } => pure(dag, id),
        };
        let lines = &mut nodes[i];
        lines.push(Stmt::Let { name: format!("n{i}"), ty: ty.clone(), value: Some(value), mutable: false });
        if carried[i] {
            for axis in [Axis::X, Axis::Y] {
                let value = match &stub_read {
                    // A stub with derivatives returns its outputs'.
                    Some((call, output)) => {
                        let (name, out_ty, _) = &dag.stubs[stub_of(&n.kind)].outputs[*output];
                        let member = format!("{}{}", ident(name), axis.suffix());
                        cast(call.clone().member(member, Ty::of(*out_ty)), &ty)
                    }
                    None => derivative(dag, Some(reflection), &carried, id, axis),
                };
                lines.push(Stmt::Let {
                    name: format!("n{i}{}", axis.suffix()),
                    ty: ty.clone(),
                    value: Some(value),
                    mutable: false,
                });
            }
        }
    }
    // A sample with implicit derivatives may not be branched around.
    if options.host_derivatives || !options.implicit_derivatives {
        super::gates::gated(dag, &live, &carried, nodes)
    } else {
        nodes.into_iter().flatten().collect()
    }
}

/// Geomprops call the function reflection gave them (sanitised and unique); every other read calls
/// `ContextRead::function_name`.
pub fn context_function(read: &ContextRead, reflection: &Reflection) -> String {
    match read {
        ContextRead::GeomProp { name, .. } => {
            let g = reflection.context.geomprops.iter().find(|g| g.name == *name).expect("live geomprop is reflected");
            g.function.clone()
        }
        other => other.function_name(),
    }
}

/// The expression of a node that needs no host data: a constant or an op.
///
/// # Panics
/// On uniforms, context reads and samples.
pub fn pure(dag: &Dag, id: NodeId) -> Expr {
    let n = dag.node(id);
    let ty = Ty::of(n.ty);
    match &n.kind {
        NodeKind::Const(value) => cast(literal(value), &ty),
        NodeKind::Op { op: o, args } => {
            let args: Vec<Expr> = args.iter().map(|a| node(*a, Ty::of(dag.node(*a).ty))).collect();
            op(o, &args, &ty)
        }
        other => panic!("{other:?} reads host data"),
    }
}

/// A texture sample with MaterialX conventions: V flipped for top-row-first uploads, `constant` address mode as
/// an explicit bounds test returning `default`. A `select` evaluates both sides, so the sample stays in uniform
/// control flow. `grad` (MaterialX uv space, like `uv`) samples with explicit gradients, the flip negating their
/// v; without implicit derivatives a plain sample reads level 0.
#[allow(clippy::too_many_arguments)]
fn sample(
    names: &ResourceNames,
    t: &TextureReflection,
    uv: Expr,
    ty: &Ty,
    default: Expr,
    grad: Option<(Expr, Expr)>,
    options: &MaterialOptions,
) -> Expr {
    let flip = |d: Expr| {
        if options.flip_v {
            Expr::construct(Ty::vec(2), vec![d.clone().swizzle("x"), Expr::unary(UnaryOp::Neg, d.swizzle("y"))])
        } else {
            d
        }
    };
    let v = if options.flip_v { sub(Expr::f32(1.0), uv.clone().swizzle("y")) } else { uv.clone().swizzle("y") };
    let st = Expr::construct(Ty::vec(2), vec![uv.clone().swizzle("x"), v]);
    let texture = Expr::name(names.texture(t.index), Ty::Texture2d);
    let sampler = Expr::name(names.sampler(t.index), Ty::Sampler);
    let fetch = match grad {
        None if options.implicit_derivatives => builtin(Builtin::TextureSample, vec![texture, sampler, st]),
        None => builtin(Builtin::TextureSampleLevel, vec![texture, sampler, st, Expr::f32(0.0)]),
        Some((dx, dy)) => builtin(Builtin::TextureSampleGrad, vec![texture, sampler, st, flip(dx), flip(dy)]),
    };
    let fetch = match ty.width() {
        Some(1) => fetch.swizzle("x"),
        Some(2) => fetch.swizzle("xy"),
        Some(3) => fetch.swizzle("xyz"),
        _ => fetch,
    };
    let outside = |c: &str| {
        let x = uv.clone().swizzle(c);
        bin(BinaryOp::Or, bin(BinaryOp::Lt, x.clone(), Expr::f32(0.0)), bin(BinaryOp::Gt, x, Expr::f32(1.0)))
    };
    let mut tests = Vec::new();
    if t.address[0] == AddressMode::Constant {
        tests.push(outside("x"));
    }
    if t.address[1] == AddressMode::Constant {
        tests.push(outside("y"));
    }
    match tests.into_iter().reduce(|a, b| bin(BinaryOp::Or, a, b)) {
        Some(cond) => select(fetch, default, cond),
        None => fetch,
    }
}
