use crate::Reflection;

use super::reserved::RESERVED;

/// Whether `name` is a keyword or reserved word of a language some back end writes.
pub fn is_reserved(name: &str) -> bool {
    RESERVED.contains(&name)
}

/// Makes an authored name a valid identifier in every language a back end writes: invalid characters become `_`,
/// a leading digit gets a `_` prefix, reserved words get a trailing `_`.
pub fn ident(name: &str) -> String {
    let mut out: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect();
    if out.is_empty() || out.starts_with(|c: char| c.is_ascii_digit()) {
        out.insert(0, '_');
    }
    // GLSL reserves every name with `__` in it, and `gl_` prefixes.
    while out.contains("__") {
        out = out.replace("__", "_");
    }
    // A lone `_` is WGSL's phony assignment token.
    if out == "_" || out.starts_with("gl_") {
        out.insert(0, 'x');
    }
    if RESERVED.contains(&out.as_str()) {
        out.push('_');
    }
    out
}

/// The parameter names of a stub or function, in input order: `ident` of each input, prefixed `p_` where it
/// would read as a node's local (`n3`, `n3_dx`, `n3_call`) or a module name (`shadewire_...`), and suffixed `_2`,
/// `_3`... where two coincide.
pub fn param_names<'a>(inputs: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for input in inputs {
        let mut base = ident(input);
        let local = base.strip_prefix('n').is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()));
        if local || base.starts_with("shadewire") {
            base = format!("p_{base}");
        }
        let mut candidate = base.clone();
        let mut n = 2;
        while out.contains(&candidate) {
            candidate = format!("{base}_{n}");
            n += 1;
        }
        out.push(candidate);
    }
    out
}

/// One unique member name per reflection uniform, index-aligned with `reflection.uniforms`.
/// Names that `ident` maps alike get `_2`, `_3`... Reflection keeps the authored names;
/// hosts fill the buffer by offset.
pub struct UniformNames {
    members: Vec<String>,
}

impl UniformNames {
    pub fn new(reflection: &Reflection) -> UniformNames {
        let mut members: Vec<String> = Vec::new();
        for u in &reflection.uniforms {
            let base = ident(&u.name);
            let mut candidate = base.clone();
            let mut n = 2;
            while members.contains(&candidate) {
                candidate = format!("{base}_{n}");
                n += 1;
            }
            members.push(candidate);
        }
        UniformNames { members }
    }

    pub fn member(&self, index: usize) -> &str {
        &self.members[index]
    }
}

/// The struct name of a shading model.
pub fn struct_name(model: &str) -> String {
    crate::model_struct_name(model)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserved_words_get_an_underscore() {
        assert_eq!(ident("filter"), "filter_");
        assert_eq!(ident("struct"), "struct_");
        assert_eq!(ident("sample"), "sample_");
        assert_eq!(ident("texture"), "texture_");
        assert_eq!(ident("base_color"), "base_color");
    }

    #[test]
    fn invalid_characters_are_replaced() {
        assert_eq!(ident("my-prop.x"), "my_prop_x");
        assert_eq!(ident("2d"), "_2d");
        assert_eq!(ident("a b"), "a_b");
        assert_eq!(ident("_"), "x_");
        assert_eq!(ident("__a"), "_a");
        assert_eq!(ident("a__b"), "a_b");
        assert_eq!(ident("gl_Position"), "xgl_Position");
    }

    #[test]
    fn parameters_never_read_as_locals_or_module_names() {
        let names = param_names(["position", "n3", "shadewire_u", "a-b", "a_b", "filter"]);
        assert_eq!(names, ["position", "p_n3", "p_shadewire_u", "a_b", "a_b_2", "filter_"]);
    }

    #[test]
    fn struct_name_is_the_ir_one() {
        assert_eq!(struct_name("open_pbr_surface"), "OpenPbrSurface");
    }
}
