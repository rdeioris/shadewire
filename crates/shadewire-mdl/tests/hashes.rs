//! `IrOptions::hashes_as_noise`, for a host without bit ops: vMaterials' flake noise reads as Worley noise and
//! every other integer hash is drawn from cell noise.

use shadewire::interpret::eval_surface;
use shadewire::testing::{ProbeTextures, probes};
use shadewire::{Dag, LOBE_MODELS, NodeKind, Op};
use shadewire_mdl::{IrOptions, Resolver, to_ir};

/// A module with vMaterials' flake noise interface (its struct and signature; the body is a stand-in hash of the
/// cell) and a xorshift on the seed it returns, as `flake_normal` does.
const FLAKES: &str = r#"mdl 1.7;
import ::df::*;
import ::math::*;
import ::state::*;

struct flake_noise_value {
    float priority;
    int rnd_seed;
    float4 carrier;
};

int hash(int seed, int i) { return (i ^ seed) * 1075385539; }

int rnd_next(int seed) {
    seed ^= seed << 13;
    seed ^= seed >>> 17;
    seed ^= seed << 5;
    return seed;
}

float rnd_value(int seed) { return math::abs(float(seed) * 0.00000000046566f); }

flake_noise_value flake_noise(
    float3 pos,
    float jitter_scale = 1.0f,
    float flake_diameter = 0.75f,
    float flake_probability = 1.0f)
{
    int3 c = int3(math::floor(pos));
    int seed = rnd_next(hash(hash(hash(0, c.x), c.y), c.z));
    float r = rnd_value(seed);
    return flake_noise_value(r < flake_probability ? r : 0.0f, seed, float4(0.0f));
}

export material flakes(float density = 0.5f) = let {
    flake_noise_value v = flake_noise(state::position() * 40.0f, 0.5f, 1.0f, density * density);
    float tint = rnd_value(rnd_next(v.rnd_seed));
} in material(
    surface: material_surface(
        scattering: df::diffuse_reflection_bsdf(tint: color(v.priority > 0.001f ? tint : 0.0f))));
"#;

fn lower(text: &str, hashes_as_noise: bool) -> (Dag, Vec<String>) {
    let options = IrOptions { hashes_as_noise, ..IrOptions::with_models(&LOBE_MODELS) };
    let ir = to_ir(text, None, None, &options, &Resolver::default()).unwrap();
    let warnings = ir.warnings.clone();
    (shadewire::optimize::optimize(&ir.dag), warnings)
}

fn count(dag: &Dag, wanted: impl Fn(&Op) -> bool) -> usize {
    dag.nodes.iter().filter(|n| matches!(&n.kind, NodeKind::Op { op, .. } if wanted(op))).count()
}

fn bit_ops(dag: &Dag) -> usize {
    count(dag, |op| matches!(op, Op::BitwiseXor | Op::BitwiseOr))
}

#[test]
fn without_the_option_the_hashes_stay() {
    let (dag, warnings) = lower(FLAKES, false);
    assert!(bit_ops(&dag) > 0);
    assert_eq!(count(&dag, |op| matches!(op, Op::WorleyNoise3d)), 0);
    assert!(!warnings.iter().any(|w| w.contains("flake")), "{warnings:?}");
}

#[test]
fn flake_noise_is_worley_noise_and_the_rest_cell_noise() {
    let (dag, warnings) = lower(FLAKES, true);
    assert_eq!(bit_ops(&dag), 0, "{}", dag.dump());
    // The distance and the nearest cell's random numbers.
    assert_eq!(count(&dag, |op| matches!(op, Op::WorleyNoise3d)), 2);
    // The xorshift on the flake's seed.
    assert!(count(&dag, |op| matches!(op, Op::CellNoise3d)) > 0);
    assert!(warnings.iter().any(|w| w.contains("flake noise read as Worley noise")), "{warnings:?}");
    assert!(dag.approximations.iter().any(|a| a.contains("integer hashes")), "{:?}", dag.approximations);
    for mut probe in probes() {
        for (name, value) in eval_surface(&dag, &mut probe, &ProbeTextures) {
            let floats = value.floats();
            assert!(floats.iter().all(|f| f.is_finite()), "{name}: {value:?}");
        }
    }
}

#[test]
fn another_flake_noise_is_left_alone() {
    // A function of that name returning something else is not vMaterials'.
    let text = FLAKES
        .replace("flake_noise_value flake_noise(", "float flake_noise(")
        .replace("return flake_noise_value(r < flake_probability ? r : 0.0f, seed, float4(0.0f));", "return r;")
        .replace("flake_noise_value v = flake_noise(", "float v = flake_noise(")
        .replace("rnd_next(v.rnd_seed)", "rnd_next(int(v * 100.0f))")
        .replace("v.priority > 0.001f", "v > 0.001f");
    let (dag, warnings) = lower(&text, true);
    assert_eq!(count(&dag, |op| matches!(op, Op::WorleyNoise3d)), 0);
    assert!(!warnings.iter().any(|w| w.contains("flake")), "{warnings:?}");
    assert_eq!(bit_ops(&dag), 0);
}
