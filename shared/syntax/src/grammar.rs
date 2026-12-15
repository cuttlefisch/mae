//! The grammars, and the names each answers to.

/// A tree-sitter grammar MAE can highlight with.
///
/// `#[non_exhaustive]`: which grammars exist depends on this crate's
/// features, so no other crate may match on the whole set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum Grammar {
    Rust,
    Toml,
    Markdown,
    Python,
    JavaScript,
    TypeScript,
    Tsx,
    Go,
    Json,
    Bash,
    Scheme,
    Yaml,
    C,
    Cpp,
    Ruby,
    /// HCL, under the name the editor has always shown for it.
    Terraform,
    Dockerfile,
    #[cfg(feature = "site-grammars")]
    PowerShell,
    #[cfg(feature = "site-grammars")]
    Ini,
    #[cfg(feature = "site-grammars")]
    Sql,
    #[cfg(feature = "site-grammars")]
    Nginx,
}

impl Grammar {
    /// Every grammar this build carries.
    pub const ALL: &'static [Grammar] = &[
        Grammar::Rust,
        Grammar::Toml,
        Grammar::Markdown,
        Grammar::Python,
        Grammar::JavaScript,
        Grammar::TypeScript,
        Grammar::Tsx,
        Grammar::Go,
        Grammar::Json,
        Grammar::Bash,
        Grammar::Scheme,
        Grammar::Yaml,
        Grammar::C,
        Grammar::Cpp,
        Grammar::Ruby,
        Grammar::Terraform,
        Grammar::Dockerfile,
        #[cfg(feature = "site-grammars")]
        Grammar::PowerShell,
        #[cfg(feature = "site-grammars")]
        Grammar::Ini,
        #[cfg(feature = "site-grammars")]
        Grammar::Sql,
        #[cfg(feature = "site-grammars")]
        Grammar::Nginx,
    ];

    /// The grammar's name: what the editor shows, and the language name its
    /// highlight configuration carries.
    pub fn name(self) -> &'static str {
        match self {
            Grammar::Rust => "rust",
            Grammar::Toml => "toml",
            Grammar::Markdown => "markdown",
            Grammar::Python => "python",
            Grammar::JavaScript => "javascript",
            Grammar::TypeScript => "typescript",
            Grammar::Tsx => "tsx",
            Grammar::Go => "go",
            Grammar::Json => "json",
            Grammar::Bash => "bash",
            Grammar::Scheme => "scheme",
            Grammar::Yaml => "yaml",
            Grammar::C => "c",
            Grammar::Cpp => "cpp",
            Grammar::Ruby => "ruby",
            Grammar::Terraform => "terraform",
            Grammar::Dockerfile => "dockerfile",
            #[cfg(feature = "site-grammars")]
            Grammar::PowerShell => "powershell",
            #[cfg(feature = "site-grammars")]
            Grammar::Ini => "ini",
            #[cfg(feature = "site-grammars")]
            Grammar::Sql => "sql",
            #[cfg(feature = "site-grammars")]
            Grammar::Nginx => "nginx",
        }
    }

    /// The compiled grammar.
    pub fn language(self) -> tree_sitter::Language {
        match self {
            Grammar::Rust => tree_sitter_rust::LANGUAGE.into(),
            Grammar::Toml => tree_sitter_toml_ng::LANGUAGE.into(),
            Grammar::Markdown => tree_sitter_md::LANGUAGE.into(),
            Grammar::Python => tree_sitter_python::LANGUAGE.into(),
            Grammar::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
            Grammar::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Grammar::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
            Grammar::Go => tree_sitter_go::LANGUAGE.into(),
            Grammar::Json => tree_sitter_json::LANGUAGE.into(),
            Grammar::Bash => tree_sitter_bash::LANGUAGE.into(),
            Grammar::Scheme => tree_sitter_scheme::LANGUAGE.into(),
            Grammar::Yaml => tree_sitter_yaml::LANGUAGE.into(),
            Grammar::C => tree_sitter_c::LANGUAGE.into(),
            Grammar::Cpp => tree_sitter_cpp::LANGUAGE.into(),
            Grammar::Ruby => tree_sitter_ruby::LANGUAGE.into(),
            Grammar::Terraform => tree_sitter_hcl::LANGUAGE.into(),
            Grammar::Dockerfile => tree_sitter_containerfile::LANGUAGE.into(),
            #[cfg(feature = "site-grammars")]
            Grammar::PowerShell => tree_sitter_powershell::LANGUAGE.into(),
            #[cfg(feature = "site-grammars")]
            Grammar::Ini => tree_sitter_ini::LANGUAGE.into(),
            #[cfg(feature = "site-grammars")]
            Grammar::Sql => tree_sitter_sequel::LANGUAGE.into(),
            #[cfg(feature = "site-grammars")]
            Grammar::Nginx => tree_sitter_nginx::LANGUAGE.into(),
        }
    }

    /// The other names a source block may give this grammar, lowercase. With
    /// [`Self::name`], these are exactly what [`Self::from_name`] accepts: it
    /// reads them, so the two cannot disagree.
    pub fn aliases(self) -> &'static [&'static str] {
        match self {
            Grammar::Markdown => &["md"],
            Grammar::Python => &["py"],
            Grammar::JavaScript => &["js"],
            Grammar::TypeScript => &["ts"],
            Grammar::Go => &["golang"],
            Grammar::Json => &["jsonc"],
            Grammar::Bash => &["sh", "shell", "zsh"],
            Grammar::Scheme => &["scm"],
            Grammar::Yaml => &["yml"],
            Grammar::Cpp => &["c++", "cxx", "cc"],
            Grammar::Ruby => &["rb"],
            Grammar::Terraform => &["tf", "hcl"],
            #[cfg(feature = "site-grammars")]
            Grammar::PowerShell => &["ps1", "pwsh"],
            #[cfg(feature = "site-grammars")]
            Grammar::Ini => &["dosini"],
            _ => &[],
        }
    }

    /// The grammar a language name selects (`rust`, `sh`, `yml`...), as a
    /// source block's `#+begin_src` line, a fenced block or a `mae:
    /// language=` modeline writes it: a grammar's [`name`](Self::name) or
    /// one of its [`aliases`](Self::aliases), case ignored. `None` for a
    /// name no grammar answers to, Org included (the editor highlights Org
    /// without tree-sitter).
    pub fn from_name(name: &str) -> Option<Grammar> {
        let name = name.to_lowercase();
        Grammar::ALL
            .iter()
            .copied()
            .find(|g| g.name() == name || g.aliases().contains(&name.as_str()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every grammar answers to its own name, so the name the editor shows
    /// for a buffer is one a source block can use.
    #[test]
    fn every_grammar_answers_to_its_own_name() {
        for &g in Grammar::ALL {
            assert_eq!(Grammar::from_name(g.name()), Some(g), "{g:?}");
            assert_eq!(
                Grammar::from_name(&g.name().to_uppercase()),
                Some(g),
                "{g:?}"
            );
        }
        for name in ["org", "emacs-lisp", "", "rustt", " rust"] {
            assert_eq!(Grammar::from_name(name), None, "{name:?}");
        }
    }

    /// Every alias selects its own grammar, in any case, and no name or
    /// alias belongs to two grammars: the list a client reads
    /// (`kb/query.capabilities`) is exactly what is matched. Kills: an alias
    /// listed but not matched, a duplicate the first grammar would win.
    #[test]
    fn every_alias_selects_its_grammar_and_no_name_is_shared() {
        let mut seen = std::collections::BTreeMap::new();
        for &g in Grammar::ALL {
            for &n in std::iter::once(&g.name()).chain(g.aliases()) {
                assert_eq!(n, n.to_lowercase(), "{g:?}: names are lowercase");
                assert_eq!(Grammar::from_name(n), Some(g), "{n}");
                assert_eq!(Grammar::from_name(&n.to_uppercase()), Some(g), "{n}");
                assert_eq!(seen.insert(n, g), None, "{n} names two grammars");
            }
        }
        // The names source blocks have always used, still matched.
        for (n, g) in [
            ("sh", Grammar::Bash),
            ("yml", Grammar::Yaml),
            ("c++", Grammar::Cpp),
            ("hcl", Grammar::Terraform),
            ("golang", Grammar::Go),
        ] {
            assert_eq!(Grammar::from_name(n), Some(g), "{n}");
        }
    }
}
