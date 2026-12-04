//! What a host's depth, pick and shadow passes need of a material: its opacity, and the coverage a hashed
//! (dithered) transparency should draw it with. Each is a DAG of its own: the material's nodes, a few nodes that
//! read the model's opacity (and transmission) fields, one surface field, optimized so only what that value needs
//! is left. The shader tree prints them as `shadewire_eval_opacity()` and `shadewire_eval_coverage()`.

use crate::optimize::optimize;
use crate::{Dag, Node, NodeId, NodeKind, Op, SurfaceField, Type, Value};

/// The single field of an opacity or coverage DAG.
pub const FIELD: &str = "opacity";

/// Rec. 709 luminance weights, as MaterialX's `luminance` defaults to.
const LUMA: [f32; 3] = [0.2126, 0.7152, 0.0722];

/// The fields a model keeps its opacity and transmission in.
struct Fields {
    opacity: Option<&'static str>,
    /// A glTF `alpha_mode` (0 opaque, 1 mask at `alpha_cutoff`, 2 blend) or UsdPreviewSurface `opacityThreshold`
    /// (above 0 cuts there).
    cutout: Cutout,
    /// `(weight, tint, ior, metalness)`: the dielectric base transmits `weight` of the light, tinted, and reflects
    /// its Fresnel F0 at normal incidence; metals transmit nothing.
    transmission: Option<(&'static str, &'static str, &'static str, &'static str)>,
}

enum Cutout {
    None,
    GltfMode,
    Threshold,
}

fn fields(dag: &Dag) -> Fields {
    let plain = |opacity| Fields { opacity: Some(opacity), cutout: Cutout::None, transmission: None };
    match dag.surface.model.as_str() {
        "open_pbr_surface" => Fields {
            transmission: Some(("transmission_weight", "transmission_color", "specular_ior", "base_metalness")),
            ..plain("geometry_opacity")
        },
        "standard_surface" => Fields {
            transmission: Some(("transmission", "transmission_color", "specular_IOR", "metalness")),
            ..plain("opacity")
        },
        // KHR_materials_transmission tints the transmitted light by the base color.
        "gltf_pbr" => Fields {
            opacity: Some("alpha"),
            cutout: Cutout::GltfMode,
            transmission: Some(("transmission", "base_color", "ior", "metallic")),
        },
        "UsdPreviewSurface" => Fields { cutout: Cutout::Threshold, ..plain("opacity") },
        "surface_unlit" => plain("opacity"),
        // A closure tree names its own cutout field (`ClosureGraph::opacity`); other models are opaque.
        _ => Fields { opacity: None, cutout: Cutout::None, transmission: None },
    }
}

struct Builder {
    dag: Dag,
}

impl Builder {
    fn add(&mut self, kind: NodeKind, ty: Type) -> NodeId {
        self.dag.add(Node { kind, ty, origin: "opacity".into() })
    }

    fn constant(&mut self, value: Value) -> NodeId {
        let ty = match value {
            Value::Color3(_) => Type::Color3,
            Value::Integer(_) => Type::Integer,
            _ => Type::Float,
        };
        self.add(NodeKind::Const(value), ty)
    }

    fn op(&mut self, op: Op, args: Vec<NodeId>) -> NodeId {
        self.add(NodeKind::Op { op, args }, Type::Float)
    }

    /// A field of the material, or `None` when the model struct lacks it.
    fn field(&self, name: &str) -> Option<(NodeId, Type)> {
        self.dag.surface.fields.iter().find(|f| f.name == name).map(|f| (f.node, f.ty))
    }

    /// A field as one float: a scalar as it is, a color as its luminance, `neutral` when absent.
    fn scalar(&mut self, name: &str, neutral: f32) -> NodeId {
        match self.field(name) {
            None => self.constant(Value::Float(neutral)),
            Some((node, ty)) if ty.is_scalar() => {
                if ty == Type::Float {
                    node
                } else {
                    self.op(Op::Convert, vec![node])
                }
            }
            Some((node, ty)) => {
                let rgb = if ty.component_count() == 3 {
                    node
                } else {
                    self.add(NodeKind::Op { op: Op::Convert, args: vec![node] }, Type::Color3)
                };
                let luma = self.constant(Value::Color3(LUMA));
                self.op(Op::DotProduct, vec![rgb, luma])
            }
        }
    }

    /// `if a >= b { yes } else { no }`.
    fn if_ge(&mut self, a: NodeId, b: NodeId, yes: NodeId, no: NodeId) -> NodeId {
        self.op(Op::IfGreaterEq, vec![a, b, yes, no])
    }

    fn opacity(&mut self, f: &Fields) -> NodeId {
        let closure_field = self.dag.surface.closure.as_ref().and_then(|c| c.opacity.clone());
        let Some(name) = f.opacity.map(str::to_string).or(closure_field) else {
            return self.constant(Value::Float(1.0));
        };
        if self.field(&name).is_none() {
            return self.constant(Value::Float(1.0));
        }
        let alpha = self.scalar(&name, 1.0);
        let one = self.constant(Value::Float(1.0));
        let zero = self.constant(Value::Float(0.0));
        match f.cutout {
            Cutout::None => alpha,
            Cutout::GltfMode => {
                let Some((mode, _)) = self.field("alpha_mode") else { return one };
                let cutoff = self.scalar("alpha_cutoff", 0.5);
                let mask = self.if_ge(alpha, cutoff, one, zero);
                let (k1, k2) = (self.constant(Value::Float(1.0)), self.constant(Value::Float(2.0)));
                let masked_or_opaque = self.if_ge(mode, k1, mask, one);
                self.if_ge(mode, k2, alpha, masked_or_opaque)
            }
            Cutout::Threshold => {
                if self.field("opacityThreshold").is_none() {
                    return alpha;
                }
                let threshold = self.scalar("opacityThreshold", 0.0);
                let cut = self.if_ge(alpha, threshold, one, zero);
                self.op(Op::IfGreater, vec![threshold, zero, cut, alpha])
            }
        }
    }

    /// `opacity × (1 − weight × (1 − metalness) × luminance(tint) × (1 − F0))`, `F0 = ((ior − 1) / (ior + 1))²`.
    fn coverage(&mut self, f: &Fields) -> NodeId {
        let opacity = self.opacity(f);
        let Some((weight, tint, ior, metalness)) = f.transmission else { return opacity };
        if !has_transmission(&self.dag) {
            return opacity;
        }
        let one = self.constant(Value::Float(1.0));
        let weight = self.scalar(weight, 0.0);
        let metalness = self.scalar(metalness, 0.0);
        let dielectric = self.op(Op::Subtract, vec![one, metalness]);
        let tint = self.scalar(tint, 1.0);
        let ior = self.scalar(ior, 1.5);
        let r = {
            let below = self.op(Op::Subtract, vec![ior, one]);
            let above = self.op(Op::Add, vec![ior, one]);
            self.op(Op::Divide, vec![below, above])
        };
        let f0 = self.op(Op::Multiply, vec![r, r]);
        let refracted = self.op(Op::Subtract, vec![one, f0]);
        let a = self.op(Op::Multiply, vec![weight, dielectric]);
        let b = self.op(Op::Multiply, vec![a, tint]);
        let passed = self.op(Op::Multiply, vec![b, refracted]);
        let blocked = self.op(Op::Subtract, vec![one, passed]);
        let zero = self.constant(Value::Float(0.0));
        let blocked = self.op(Op::Clamp, vec![blocked, zero, one]);
        self.op(Op::Multiply, vec![opacity, blocked])
    }
}

/// `dag` with a single float field computed by `build`, optimized: dead code gone, constants folded.
fn sub_dag(dag: &Dag, build: impl FnOnce(&mut Builder, &Fields) -> NodeId) -> Dag {
    let f = fields(dag);
    let mut b = Builder { dag: dag.clone() };
    let node = build(&mut b, &f);
    let mut out = b.dag;
    // The closure pass would prune by the material's fields, which are gone.
    out.surface.closure = None;
    out.compounds.clear();
    out.surface.fields = vec![SurfaceField { name: FIELD.into(), ty: Type::Float, node }];
    optimize(&out)
}

/// The material's opacity alone: 1 opaque, 0 cut away. A cutout (glTF MASK, a UsdPreviewSurface threshold) is
/// already 0 or 1; a color opacity reads as its luminance.
pub fn opacity_dag(dag: &Dag) -> Dag {
    sub_dag(dag, |b, f| b.opacity(f))
}

/// The coverage a hashed transparency should draw the material with: its opacity, less the light the dielectric
/// base transmits. An approximation: a transmissive surface does not hide what is behind it, so it covers what it
/// reflects (F0 at normal incidence) and absorbs (`1 − luminance(tint)`). Clear glass of IOR 1.5 covers 4 %,
/// dark tinted glass nearly all.
pub fn coverage_dag(dag: &Dag) -> Dag {
    sub_dag(dag, |b, f| b.coverage(f))
}

/// Whether the model's transmission is on: its weight field is present and not the constant 0.
pub fn has_transmission(dag: &Dag) -> bool {
    let Some((weight, ..)) = fields(dag).transmission else { return false };
    let Some(field) = dag.surface.fields.iter().find(|f| f.name == weight) else { return false };
    !matches!(dag.node(field.node).kind, NodeKind::Const(Value::Float(w)) if w == 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interpret::{NoTextures, eval_surface};
    use crate::*;

    fn constant(dag: &mut Dag, name: &str, value: Value) {
        let ty = match value {
            Value::Color3(_) => Type::Color3,
            Value::Integer(_) => Type::Integer,
            _ => Type::Float,
        };
        let node = dag.add(Node { kind: NodeKind::Const(value), ty, origin: String::new() });
        dag.surface.fields.push(SurfaceField { name: name.into(), ty, node });
    }

    struct Zero;
    impl crate::interpret::ContextSource for Zero {
        fn read(&mut self, read: &ContextRead) -> Value {
            Value::zero(read.ty())
        }
        fn transform(&mut self, _: TransformKind, _: Space, _: Space, v: [f32; 3]) -> [f32; 3] {
            v
        }
    }

    fn value(dag: &Dag) -> f32 {
        let out = eval_surface(dag, &mut Zero, &NoTextures);
        out[0].1.as_f32()
    }

    #[test]
    fn a_model_without_opacity_is_opaque() {
        let mut dag = Dag::new("disney_principled");
        constant(&mut dag, "baseColor", Value::Color3([0.5; 3]));
        let o = opacity_dag(&dag);
        assert_eq!(o.nodes.len(), 1);
        assert_eq!(value(&o), 1.0);
    }

    #[test]
    fn gltf_alpha_modes() {
        for (mode, want) in [(0, 1.0), (1, 0.0), (2, 0.25)] {
            let mut dag = Dag::new("gltf_pbr");
            constant(&mut dag, "alpha", Value::Float(0.25));
            constant(&mut dag, "alpha_mode", Value::Integer(mode));
            constant(&mut dag, "alpha_cutoff", Value::Float(0.5));
            let o = opacity_dag(&dag);
            assert_eq!(value(&o), want, "mode {mode}");
            assert_eq!(o.nodes.len(), 1, "mode {mode} folds to a constant");
        }
    }

    #[test]
    fn clear_glass_covers_its_reflection_and_dark_glass_nearly_all() {
        let glass = |tint: f32| {
            let mut dag = Dag::new("open_pbr_surface");
            constant(&mut dag, "transmission_weight", Value::Float(1.0));
            constant(&mut dag, "transmission_color", Value::Color3([tint; 3]));
            constant(&mut dag, "specular_ior", Value::Float(1.5));
            value(&coverage_dag(&dag))
        };
        assert!((glass(1.0) - 0.04).abs() < 1e-5, "{}", glass(1.0));
        assert_eq!(glass(0.0), 1.0);
    }

    #[test]
    fn standard_surface_opacity_is_its_luminance() {
        let mut dag = Dag::new("standard_surface");
        constant(&mut dag, "opacity", Value::Color3([1.0, 0.0, 0.0]));
        assert!((value(&opacity_dag(&dag)) - 0.2126).abs() < 1e-6);
    }
}
