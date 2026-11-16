//! `::base` functions the evaluator does not run from their source: the noise primitives, which index permutation
//! tables at run time, as MaterialX's noise. Everything above them (octaves, turbulence, the texture_return) runs
//! as `::base` writes it.

use shadewire::{Error, Op, Type, Value};

use crate::ast::Function;
use crate::eval::{Eval, Frame};
use crate::types::{Scalar, Ty};
use crate::value::{Num, V, Val};

/// The step of the finite differences that stand in for analytic noise derivatives.
const EPSILON: f32 = 1.0e-3;

fn kf(x: f32) -> Num {
    Num::Known(Value::Float(x))
}

impl<'p, 'a> Eval<'p, 'a> {
    /// The value of a `::base` function with a handler of its own; `None` to evaluate its source.
    pub fn native(
        &mut self,
        f: &Frame,
        func: &Function,
        args: &[(String, Val)],
        ret: Option<&Ty>,
        line: u32,
    ) -> Result<Option<Val>, Error> {
        if let Some(v) = self.shadewire_library(func, args, ret)? {
            return Ok(Some(v));
        }
        if let Some(v) = self.flake_noise(func, args, ret, line)? {
            return Ok(Some(v));
        }
        if self.program.modules[f.module].name != "::base" {
            return Ok(None);
        }
        let origin = format!("base::{}", func.name);
        let fail = |e: &Self, m: String| e.error(f, line, m);
        let first = args.first().map(|(_, v)| v.clone());
        let width = first.as_ref().and_then(|v| v.ty.width());
        let result = match (func.name.as_str(), width, args.len()) {
            ("perlin_noise", Some(_), 1) => {
                self.warn_noise("Perlin");
                let p = self.noise_position(first.as_ref().expect("an argument"), &origin)?;
                Some(Val::new(Ty::FLOAT, V::Num(self.perlin(&p, &origin)?)))
            }
            ("perlin_noise_deriv", Some(4), 1) => {
                self.warn_noise("Perlin");
                let p = self.noise_position(first.as_ref().expect("an argument"), &origin)?;
                let value = self.perlin(&p, &origin)?;
                let deriv = self.finite_difference(&p, &value, &origin, &mut |s, q, o| s.perlin(q, o))?;
                self.noise_struct(ret, &[("value", Ty::FLOAT, value), ("deriv", vec3(), deriv)], line)?
            }
            ("mi_noise", Some(3), 1) if first.as_ref().is_some_and(|v| v.ty.scalar() == Some(Scalar::Int)) => {
                self.warn_noise("cell");
                let v = first.expect("an argument");
                let v = self.convert_val(v, &vec3(), true, &origin).map_err(|m| fail(self, m))?;
                let p = v.num().expect("a vector").clone();
                let value = self.emit(Op::CellNoise3d, &[p], Type::Float, &origin)?;
                let grad = Num::Known(Value::Vector3([0.0; 3]));
                self.noise_struct(ret, &[("grad", vec3(), grad), ("val", Ty::FLOAT, value)], line)?
            }
            ("mi_noise", Some(3), 1) => {
                self.warn_noise("Perlin");
                let p = first.expect("an argument").num().expect("a vector").clone();
                let value = self.unit_perlin(&p, &origin)?;
                let grad = self.finite_difference(&p, &value, &origin, &mut |s, q, o| s.unit_perlin(q, o))?;
                self.noise_struct(ret, &[("grad", vec3(), grad), ("val", Ty::FLOAT, value)], line)?
            }
            ("worley_noise" | "worley_noise_deriv", Some(3), 4) => {
                self.warn_noise("Worley");
                let p = first.expect("an argument").num().expect("a vector").clone();
                let jitter = args[1].1.num().cloned().unwrap_or(kf(1.0));
                if args[2].1.known_int() != Some(0) {
                    self.warn("::base Worley noise with a metric other than Euclidean read as Euclidean");
                }
                if args[3].1.known_f32().is_none_or(|e| e < 1.0) {
                    self.warn("::base Worley noise edges read as cell distances");
                }
                let f1f2 = self.emit(
                    Op::WorleyNoise3d,
                    &[p.clone(), jitter, Num::Known(Value::Integer(0))],
                    Type::Vector2,
                    &origin,
                )?;
                // The nearest cells' positions are the cell centres.
                let floor = self.emit(Op::Floor, std::slice::from_ref(&p), Type::Vector3, &origin)?;
                let centre = self.emit(Op::Add, &[floor, kf(0.5)], Type::Vector3, &origin)?;
                let mut fields = vec![
                    ("nearest_pos_0", vec3(), centre.clone()),
                    ("nearest_pos_1", vec3(), centre),
                    ("val", Ty::float_vector(2), f1f2.clone()),
                ];
                if func.name == "worley_noise_deriv" {
                    let f1 = self.extract(&f1f2, 0, &origin).map_err(|m| fail(self, m))?;
                    let f2 = self.extract(&f1f2, 1, &origin).map_err(|m| fail(self, m))?;
                    let d0 = self.finite_difference(&p, &f1, &origin, &mut |s, q, o| s.worley(q, 0, o))?;
                    let d1 = self.finite_difference(&p, &f2, &origin, &mut |s, q, o| s.worley(q, 1, o))?;
                    fields.push(("deriv_0", vec3(), d0));
                    fields.push(("deriv_1", vec3(), d1));
                }
                self.noise_struct(ret, &fields, line)?
            }
            _ => None,
        };
        Ok(result)
    }

    /// Shadewire's own noise functions, as its MDL writer prints them, read back as the IR ops they print: their
    /// hashes need bit operations on run-time integers, which the IR has none of.
    fn shadewire_library(
        &mut self,
        func: &Function,
        args: &[(String, Val)],
        ret: Option<&Ty>,
    ) -> Result<Option<Val>, Error> {
        let Some(rest) = func.name.strip_prefix("shadewire_") else { return Ok(None) };
        let Some((ret, ir)) = ret.and_then(|t| t.ir().map(|ir| (t.clone(), ir))) else { return Ok(None) };
        let nums: Option<Vec<Num>> = args.iter().map(|(_, v)| v.num().cloned()).collect();
        let Some(nums) = nums else { return Ok(None) };
        let dim3 = rest.ends_with("_3d");
        let pick = |two: Op, three: Op| if dim3 { three } else { two };
        let (op, op_args) = match (rest.split('_').next(), nums.len()) {
            (Some("perlin"), 1) if rest.starts_with("perlin_noise_") => {
                (pick(Op::Noise2d, Op::Noise3d), vec![kf(1.0), kf(0.0), nums[0].clone()])
            }
            (Some("fractal"), 4) if rest.starts_with("fractal_noise_") => {
                let a = vec![kf(1.0), nums[1].clone(), nums[2].clone(), nums[3].clone(), nums[0].clone()];
                (pick(Op::Fractal2d, Op::Fractal3d), a)
            }
            (Some("cell"), 1) if rest.starts_with("cell_noise_float_") => {
                (pick(Op::CellNoise2d, Op::CellNoise3d), vec![nums[0].clone()])
            }
            // The writer prints metric 0 (Euclidean), the only one the IR's op computes.
            (Some("worley"), 4) if rest.starts_with("worley_noise_") && nums[3].known() == Some(&Value::Integer(0)) => {
                (pick(Op::WorleyNoise2d, Op::WorleyNoise3d), vec![nums[0].clone(), nums[1].clone(), nums[2].clone()])
            }
            _ => return Ok(None),
        };
        let n = self.emit(op, &op_args, ir, &func.name)?;
        Ok(Some(Val::new(ret, V::Num(n))))
    }

    /// vMaterials' `flake_noise(pos, jitter_scale, flake_diameter, flake_probability)` (car paints, flake plastics
    /// and fabrics), for a host without bit ops (`IrOptions::hashes_as_noise`): its 27 cells of hashed, randomly
    /// rotated cubes as Worley noise, the nearest jittered cell's flake. The flake is the sphere of the cube's volume;
    /// its probability rises so as much of the surface is covered as by the overlapping cubes; its priority and seed
    /// are the cell's random numbers. A host builds it from one Voronoi texture instead of thousands of nodes.
    fn flake_noise(
        &mut self,
        func: &Function,
        args: &[(String, Val)],
        ret: Option<&Ty>,
        line: u32,
    ) -> Result<Option<Val>, Error> {
        if !self.e.options.hashes_as_noise || func.name != "flake_noise" || args.len() != 4 {
            return Ok(None);
        }
        let Some(Ty::Struct(id)) = ret else { return Ok(None) };
        if self.field_index(*id, "priority").is_none() || self.field_index(*id, "rnd_seed").is_none() {
            return Ok(None);
        }
        let float = Ty::FLOAT;
        if args[0].1.ty != vec3() || args[1..].iter().any(|(_, v)| v.ty != float) {
            return Ok(None);
        }
        let nums: Option<Vec<Num>> = args.iter().map(|(_, v)| v.num().cloned()).collect();
        let Some(nums) = nums else { return Ok(None) };
        let [pos, jitter, diameter, probability] = <[Num; 4]>::try_from(nums).expect("four arguments");
        self.warn("vMaterials flake noise read as Worley noise (similar flakes, not the same ones)");
        let o = "flake_noise";
        let f = Type::Float;
        // The largest flake its neighbours' cells hold: `(1.5 - 0.5 jitter) / sqrt(3)`, as the original clamps.
        let half_jitter = self.emit(Op::Multiply, &[jitter.clone(), kf(0.5)], f, o)?;
        let room = self.emit(Op::Subtract, &[kf(1.5), half_jitter], f, o)?;
        let largest = self.emit(Op::Multiply, &[room, kf(1.0 / 3f32.sqrt())], f, o)?;
        let half = self.emit(Op::Min, &[diameter, largest], f, o)?;
        // A cube of half-size `half`, randomly turned: the sphere of its volume, (6 / pi)^(1/3) of `half`.
        let radius = self.emit(Op::Multiply, &[half.clone(), kf((6.0 / std::f32::consts::PI).cbrt())], f, o)?;
        // Cubes overlap, `8 half^3` of them over a point when every cell has one, so a point is in one with
        // `1 - exp(-8 half^3 p)`: the nearest cell's flake shows with that.
        let squared = self.emit(Op::Multiply, &[half.clone(), half.clone()], f, o)?;
        let cubed = self.emit(Op::Multiply, &[squared, half], f, o)?;
        let volume = self.emit(Op::Multiply, &[cubed, kf(-8.0)], f, o)?;
        let exponent = self.emit(Op::Multiply, &[volume, probability], f, o)?;
        let missed = self.emit(Op::Exp, &[exponent], f, o)?;
        let shown = self.emit(Op::Subtract, &[kf(1.0), missed], f, o)?;
        let distance =
            self.emit(Op::WorleyNoise3d, &[pos.clone(), jitter.clone(), Num::Known(Value::Integer(0))], f, o)?;
        let cell = self.emit(Op::WorleyNoise3d, &[pos, jitter, Num::Known(Value::Integer(1))], Type::Vector3, o)?;
        let bad = |e: &Self, m: String| e.bad(Default::default(), format!("{o}: {m}"));
        let [chance, rank, seed] = [0, 1, 2].map(|i| self.extract(&cell, i, o).map_err(|m| bad(self, m)));
        let (chance, rank, seed) = (chance?, rank?, seed?);
        let inside = self.emit(Op::IfGreater, &[radius, distance, rank, kf(0.0)], f, o)?;
        let priority = self.emit(Op::IfGreater, &[shown, chance, inside, kf(0.0)], f, o)?;
        // The seed over the signed 32 bits, 0 where no flake is (as the original leaves it).
        let centred = self.emit(Op::Subtract, &[seed, kf(0.5)], f, o)?;
        let spread = self.emit(Op::Multiply, &[centred, kf(4_294_967_040.0)], f, o)?;
        let as_int = self.emit(Op::Convert, &[spread], Type::Integer, o)?;
        let zero = Num::Known(Value::Integer(0));
        let rnd_seed = self.emit(Op::IfGreater, &[priority.clone(), kf(0.0), as_int, zero], Type::Integer, o)?;
        let int = Ty::Scalar(Scalar::Int);
        self.noise_struct(ret, &[("priority", float, priority), ("rnd_seed", int, rnd_seed)], line)
    }

    fn warn_noise(&mut self, kind: &str) {
        self.warn(format!("::base {kind} noise approximated by MaterialX's noise"));
    }

    /// The `vector3` position of a noise argument: a float, float2 or float3 as it is (padded with zeros), a
    /// float4's time component moving the position along a fixed direction.
    fn noise_position(&mut self, v: &Val, origin: &str) -> Result<Num, Error> {
        let fail = |e: &Self, m: String| e.bad(Default::default(), format!("{origin}: {m}"));
        let mut parts = self.parts(v, origin).map_err(|m| fail(self, m))?;
        if parts.len() == 4 {
            let w = parts.pop().expect("four parts");
            if w.known().is_none_or(|x| x.as_f32() != 0.0) {
                for (p, k) in parts.iter_mut().zip([0.37f32, 0.61, 0.19]) {
                    let shift = self.emit(Op::Multiply, &[w.clone(), kf(k)], Type::Float, origin)?;
                    *p = self.emit(Op::Add, &[p.clone(), shift], Type::Float, origin)?;
                }
            }
        }
        while parts.len() < 3 {
            parts.push(kf(0.0));
        }
        let v = self.from_parts(&vec3(), parts, origin).map_err(|m| fail(self, m))?;
        Ok(v.num().expect("a vector").clone())
    }

    /// Perlin noise in about [-1, 1].
    fn perlin(&mut self, p: &Num, origin: &str) -> Result<Num, Error> {
        self.emit(Op::Noise3d, &[kf(1.0), kf(0.0), p.clone()], Type::Float, origin)
    }

    /// Perlin noise in about [0, 1].
    fn unit_perlin(&mut self, p: &Num, origin: &str) -> Result<Num, Error> {
        self.emit(Op::Noise3d, &[kf(0.5), kf(0.5), p.clone()], Type::Float, origin)
    }

    /// Worley distance `index` (F1, F2).
    fn worley(&mut self, p: &Num, index: u32, origin: &str) -> Result<Num, Error> {
        let f =
            self.emit(Op::WorleyNoise3d, &[p.clone(), kf(1.0), Num::Known(Value::Integer(0))], Type::Vector2, origin)?;
        self.extract(&f, index, origin).map_err(|m| self.bad(Default::default(), m))
    }

    /// The gradient of `f` at `p` by forward differences, given `f(p)`.
    fn finite_difference(
        &mut self,
        p: &Num,
        at_p: &Num,
        origin: &str,
        f: &mut dyn FnMut(&mut Self, &Num, &str) -> Result<Num, Error>,
    ) -> Result<Num, Error> {
        let mut parts = Vec::new();
        for axis in 0..3 {
            let mut d = [0.0f32; 3];
            d[axis] = EPSILON;
            let q = self.emit(Op::Add, &[p.clone(), Num::Known(Value::Vector3(d))], Type::Vector3, origin)?;
            let fq = f(self, &q, origin)?;
            let diff = self.emit(Op::Subtract, &[fq, at_p.clone()], Type::Float, origin)?;
            parts.push(self.emit(Op::Divide, &[diff, kf(EPSILON)], Type::Float, origin)?);
        }
        let v = self.from_parts(&vec3(), parts, origin).map_err(|m| self.bad(Default::default(), m))?;
        Ok(v.num().expect("a vector").clone())
    }

    /// A value of the struct `ret` with the named fields set, the rest at their defaults.
    fn noise_struct(&mut self, ret: Option<&Ty>, fields: &[(&str, Ty, Num)], line: u32) -> Result<Option<Val>, Error> {
        let Some(Ty::Struct(id)) = ret else { return Ok(None) };
        let mut given = Vec::new();
        for (name, ty, n) in fields {
            if let Some(i) = self.field_index(*id, name) {
                given.push((i, Val::new(ty.clone(), V::Num(n.clone()))));
            }
        }
        self.construct_struct(*id, given, line).map(Some)
    }
}

fn vec3() -> Ty {
    Ty::Vector(Scalar::Float, 3)
}
