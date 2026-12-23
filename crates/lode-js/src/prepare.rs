//! Scripts compiled ahead by the thread that fetched them.
//!
//! The front end needs no context, so the thread that has the text runs it. The page's thread
//! gets the result with the text and [keeps](PreparedScript::keep) it; the evaluation that
//! comes later finds it there. Without one, everything works the same and takes longer.

use std::rc::Rc;

use boa_engine::script::{CodeCache, Prepared};

use crate::modules::ModuleType;
use crate::{Limits, check_nesting, origin};

/// Whose compiled scripts a page finds again. How long a script takes to compile tells whether
/// it was here before, so a document shares them only with documents of its own origin under a
/// top-level page of the same origin.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CodePartition(Option<Rc<str>>);

impl CodePartition {
    /// The partition of a document with the (serialized) `origin` in the page with the origin
    /// `top_level`. An opaque origin (`null`) has none, and its scripts are not kept.
    pub fn new(top_level: &str, origin: &str) -> Self {
        let named = top_level != "null" && origin != "null";
        CodePartition(named.then(|| format!("{top_level} {origin}").into()))
    }

    /// Makes it the partition of this thread, before anything is compiled for its document.
    pub fn enter(&self) {
        boa_engine::script::partition_code_cache(self.0.as_deref());
    }
}

/// A script or module that is parsed and compiled as far as it goes without a context.
#[derive(Debug)]
pub struct PreparedScript(Prepared);

/// What is known on the page's thread about a script that another thread is to fetch.
#[derive(Clone, Debug)]
pub struct Preparation {
    /// `None` for a classic script.
    module: Option<ModuleType>,
    known: CodeCache,
    limits: Limits,
}

impl Preparation {
    /// Call it on the thread that is going to run the script in a document of `partition`.
    pub fn new(module: Option<ModuleType>, limits: Limits, partition: &CodePartition) -> Self {
        partition.enter();
        Preparation {
            module,
            known: CodeCache::here(),
            limits,
        }
    }

    /// Compiles `source`, which came from `url` and is `muted` as [`crate::event_loop`] has it.
    /// `None` when there is nothing to gain, or the evaluation is to report what is wrong.
    pub fn run(&self, source: &str, url: &str, muted: bool) -> Option<PreparedScript> {
        if source.len() > self.limits.max_source_bytes
            || !check_nesting(
                source,
                self.limits.max_nesting,
                self.limits.max_operator_run,
            )
        {
            return None;
        }
        let path = origin::expected_path(url, muted)?;
        let prepared = match self.module {
            None => Prepared::script(source.as_bytes(), path, &self.known),
            Some(ModuleType::JavaScript) => Prepared::module(source.as_bytes(), path, &self.known),
            Some(ModuleType::Json | ModuleType::Css) => None,
        };
        prepared.map(PreparedScript)
    }
}

impl PreparedScript {
    /// Keeps it on this thread for the next evaluation, in a document of `partition`, of the
    /// text it was made from.
    pub fn keep(self, partition: &CodePartition) {
        partition.enter();
        self.0.keep();
    }

    /// How many this thread was given to keep, and how many of them it has evaluated since.
    pub fn counts() -> (u64, u64) {
        Prepared::counts()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_is_found_again_in_its_own_partition_alone() {
        let (a, b) = ("https://a.test", "https://b.test");
        let source = format!("var a = 1; //{}", " ".repeat(1000));
        let url = "https://a.test/a.js";
        let new = |partition: &CodePartition| {
            let prepared = Preparation::new(None, Limits::default(), partition);
            prepared.run(&source, url, false).is_some()
        };
        let own = CodePartition::new(a, a);
        own.enter();
        // It is kept from the second time on.
        for _ in 0..2 {
            assert!(new(&own));
            let prepared = Prepared::script(source.as_bytes(), url, &CodeCache::here()).unwrap();
            PreparedScript(prepared).keep(&own);
            let context = &mut boa_engine::Context::default();
            let text = boa_engine::Source::from_bytes(&source).with_path(std::path::Path::new(url));
            boa_engine::Script::parse(text, None, context).unwrap();
        }
        assert!(!new(&own));
        assert!(new(&CodePartition::new(b, a)));
        assert!(new(&CodePartition::new(a, b)));
        assert!(new(&CodePartition::new(a, "null")));
        assert!(!new(&own));
    }

    #[test]
    fn only_sources_within_the_limits_are_prepared() {
        let own = CodePartition::default();
        let limits = Limits {
            max_source_bytes: 100,
            max_nesting: 4,
            ..Limits::default()
        };
        let script = Preparation::new(None, limits, &own);
        let url = "https://a.test/a.js";
        assert!(script.run("var a = [1]", url, false).is_some());
        assert!(script.run("var a = [[[[[1]]]]]", url, false).is_none());
        assert!(script.run(&" ".repeat(101), url, false).is_none());
        assert!(script.run("var var", url, false).is_none());
        assert!(script.run("import 'a'", url, false).is_none());
        assert!(script.run("var a", "lodestone:x", false).is_none());
        let module = |kind| Preparation::new(Some(kind), limits, &own);
        assert!(
            module(ModuleType::JavaScript)
                .run("import 'a'", url, false)
                .is_some()
        );
        assert!(module(ModuleType::Json).run("1", url, false).is_none());
    }
}
