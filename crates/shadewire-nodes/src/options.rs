//! What every front end decides about the IR it produces: which models the host accepts and how values are read.

/// The models most hosts map; `surface::KNOWN_MODELS` has two more, and `surface::CLOSURE_MODEL` opens every
/// model not listed into its closure tree.
pub const DEFAULT_MODELS: [&str; 4] = ["open_pbr_surface", "standard_surface", "gltf_pbr", "surface_unlit"];

#[derive(Clone, Debug, PartialEq)]
pub struct IrOptions {
    /// Surface models the host accepts; a material of another model is `Error::NoTranslation`.
    pub models: Vec<String>,
    /// The colorspace authored colors are converted to.
    pub working_colorspace: String,
    /// Authored surface values and top-level interface values become uniforms.
    pub values_as_uniforms: bool,
    /// For untrusted documents: the most IR nodes lowering may create before it fails with `Error::Limit`.
    pub max_nodes: Option<usize>,
    /// Distill closure trees to `open_pbr_surface` when the host accepts it: a material that would open into a
    /// closure tree (an MDL material, a pbrlib `surface`, a named model the host does not accept) comes out as an
    /// `open_pbr_surface` whose fields are computed from the tree's lobes and weights (see `surface::distill`).
    pub distill: bool,
    /// With `distill`: a dielectric reflection layer's weight scales its whole Fresnel curve, as MDL's weighted
    /// `custom_curve_layer` does (OmniPBR's `specular_level`), rather than its normal-incidence reflectance alone, as
    /// `open_pbr_surface`'s `specular_weight` does. Under a metal the weight still goes into `specular_weight`
    /// (blended to one by `base_metalness`), with `specular_ior` keeping the normal-incidence reflectance; for a host
    /// whose Fresnel takes `specular_weight` as its grazing reflectance too.
    pub distill_weighted_grazing: bool,
    /// For a host without bit ops on integers (Blender's shader nodes): integer hashes (chains through `^`, `|`, a
    /// run-time mask or shift) are drawn from cell noise, and noise built on them that a host noise stands in for
    /// (vMaterials' `flake_noise`) is that noise. Random as the original, not its numbers.
    pub hashes_as_noise: bool,
    /// What a MaterialX node whose nodedef has no implementation for the target becomes.
    pub stubs: Stubs,
}

/// What MaterialX elaboration does with a node whose nodedef has no implementation (`IrOptions::stubs`).
/// Lowerings that create stubs on purpose create them whatever this says, and a nodedef with an `<implementation>`
/// carrying `sourcecode` (for a host's target) is a stub call whatever this says.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Stubs {
    /// The node is an error ("no implementation for ND_..."), so a typo in a node name never becomes a host call.
    #[default]
    Refuse,
    /// The node is a host stub call (`NodeKind::Stub`): every such node (`None`), or only those whose node name
    /// is listed or starts with a listed prefix ending in `*` (`"unreal_vt_*"`).
    Host(Option<Vec<String>>),
}

impl Stubs {
    /// Whether a node of category `node` without implementation becomes a stub call.
    pub fn accepts(&self, node: &str) -> bool {
        match self {
            Stubs::Refuse => false,
            Stubs::Host(None) => true,
            Stubs::Host(Some(names)) => names.iter().any(|n| match n.strip_suffix('*') {
                Some(prefix) => node.starts_with(prefix),
                None => n == node,
            }),
        }
    }
}

impl Default for IrOptions {
    fn default() -> IrOptions {
        IrOptions::with_models(&DEFAULT_MODELS)
    }
}

impl IrOptions {
    /// The defaults, accepting `models`.
    pub fn with_models(models: &[&str]) -> IrOptions {
        IrOptions {
            models: models.iter().map(|m| m.to_string()).collect(),
            working_colorspace: "lin_rec709".to_string(),
            values_as_uniforms: true,
            max_nodes: None,
            distill: false,
            distill_weighted_grazing: false,
            hashes_as_noise: false,
            stubs: Stubs::Refuse,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_the_four_models_most_hosts_map() {
        let o = IrOptions::default();
        assert_eq!(o.models, DEFAULT_MODELS.iter().map(|m| m.to_string()).collect::<Vec<_>>());
        assert_eq!(o.working_colorspace, "lin_rec709");
        assert!(o.values_as_uniforms);
        assert_eq!(o.max_nodes, None);
        assert!(!o.distill);
        assert_eq!(o.stubs, Stubs::Refuse);
    }

    #[test]
    fn stubs_accept_listed_names_and_prefixes() {
        let listed = Stubs::Host(Some(vec!["unreal_vt_*".into(), "probe".into()]));
        assert!(listed.accepts("unreal_vt_RVT_Env") && listed.accepts("probe"));
        assert!(!listed.accepts("probe2") && !listed.accepts("unreal_other"));
        assert!(Stubs::Host(None).accepts("anything"));
        assert!(!Stubs::Refuse.accepts("anything"));
    }

    #[test]
    fn with_models_keeps_the_other_defaults() {
        let o = IrOptions::with_models(&["surface"]);
        assert_eq!(o.models, ["surface"]);
        assert!(o.values_as_uniforms);
    }
}
