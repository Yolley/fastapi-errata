//! Masks: handler, `contextlib.suppress`, decorator and pragma mask specs, and their bit sets (spec 4.7).

use smallvec::SmallVec;

use crate::patterns::Pattern;
use crate::pipeline::Budget;
use crate::resolve::classes::{self, ErrorTable};
use crate::resolve::link::{ClassId, FuncId};
use crate::resolve::{Resolver, Scope, Target, Targets};
use crate::scan::facts::{GuardKind, NONE, Node, NodeId, Pragma};

use super::{Builder, Catch, Graph, MaskSpec};

impl Builder<'_, '_> {
    pub(super) fn intern_mask(&mut self, spec: MaskSpec) -> u32 {
        if spec.is_empty() {
            return 0;
        }
        if let Some(&id) = self.mask_index.get(&spec) {
            return id;
        }
        let id = self.graph.masks.len() as u32;
        self.graph.masks.push(spec.clone());
        self.mask_index.insert(spec, id);
        id
    }

    pub(super) fn pragma_spec(&mut self, file: u32, line: u32) -> Option<MaskSpec> {
        match self.resolver.program.files[file as usize].pragma_at(line)? {
            Pragma::All => Some(MaskSpec { all: true, ..MaskSpec::default() }),
            Pragma::Patterns(patterns) => {
                let id = if let Some(&id) = self.pattern_set_index.get(&(file, line)) {
                    id
                } else {
                    let id = self.graph.pattern_sets.len() as u32;
                    self.graph.pattern_sets.push(patterns.clone());
                    self.pattern_set_index.insert((file, line), id);
                    id
                };
                Some(MaskSpec { patterns: smallvec::smallvec![id], ..MaskSpec::default() })
            }
        }
    }

    /// Mask specs of a function's guard frames, index `0` being "no guard".
    pub(super) fn frame_specs(&mut self, scope: Scope) -> Vec<MaskSpec> {
        let program = self.resolver.program;
        let facts = program.func(scope.func);
        let mut specs = vec![MaskSpec::default(); facts.guards.len() + 1];
        for (index, frame) in facts.guards.iter().enumerate() {
            let own = match &frame.kind {
                GuardKind::Try(handlers) => {
                    let handlers: Vec<(Catch, bool)> =
                        handlers.iter().map(|&(node, swallows)| (self.catch_of(scope, node), swallows)).collect();
                    MaskSpec::frame(handlers)
                }
                GuardKind::Suppress(call) => {
                    let file = &program.files[scope.file as usize];
                    let mut catch = Catch::default();
                    if let Some(record) = file.call(*call).copied() {
                        let mut callee = Targets::new();
                        self.resolver.eval(scope, record.callee, 0, &mut callee);
                        if callee.contains(&Target::External(self.suppress_sym)) {
                            for arg in file.call_args(&record) {
                                if arg.keyword.is_none() {
                                    self.catch_into(scope, arg.value, &mut catch);
                                }
                            }
                        }
                    }
                    MaskSpec::frame([(catch, true)])
                }
            };
            let parent = frame.parent as usize;
            let parent_spec = specs.get(parent).cloned().unwrap_or_default();
            specs[index + 1] = parent_spec.union(&own);
        }
        specs
    }

    /// What a handler catching the type expression `node` includes; [`NONE`] is a bare `except:`.
    fn catch_of(&mut self, scope: Scope, node: NodeId) -> Catch {
        let mut catch = Catch::default();
        if node == NONE {
            catch.all = true;
        } else {
            self.catch_into(scope, node, &mut catch);
        }
        catch
    }

    /// Add what catching `node` (a type or a tuple written in place) includes. A name bound to a tuple is not
    /// followed.
    fn catch_into(&mut self, scope: Scope, node: NodeId, catch: &mut Catch) {
        let file = &self.resolver.program.files[scope.file as usize];
        let nodes: SmallVec<[NodeId; 4]> = if let Node::Tuple(start, len) = file.node(node) {
            file.list(start, len).iter().copied().collect()
        } else {
            smallvec::smallvec![node]
        };
        for node in nodes {
            let mut targets = Targets::new();
            self.resolver.eval(scope, node, 0, &mut targets);
            for target in targets {
                if self.resolver.is_base_class_target(target) {
                    catch.all = true;
                }
                match target {
                    Target::External(path) if self.exception_syms.contains(&path) => catch.all = true,
                    Target::Class(class)
                        if self.table.is_error_class[class as usize] && !catch.classes.contains(&class) =>
                    {
                        catch.classes.push(class);
                    }
                    _ => {}
                }
            }
        }
        catch.classes.sort_unstable();
    }

    /// The mask of the swallowing decorators of `func` (spec 4.7), evaluated where the decorators are.
    pub(super) fn decorator_spec(&mut self, func: FuncId, ctx: ClassId) -> MaskSpec {
        let program = self.resolver.program;
        let decorators = &program.func(func).decorators;
        if decorators.is_empty() || (self.swallowing_syms.is_empty() && self.swallowing_funcs.is_empty()) {
            return MaskSpec::default();
        }
        let scope = self.resolver.annotation_scope(func, ctx);
        let mut spec = MaskSpec::default();
        for decorator in decorators {
            let mut targets = Targets::new();
            self.resolver.eval(scope, decorator.callee, 0, &mut targets);
            let swallowing = targets.iter().any(|target| match *target {
                Target::External(path) => self.swallowing_syms.contains(&path),
                Target::Func { func, .. } => self.swallowing_funcs.contains(&func),
                _ => false,
            });
            if swallowing {
                let catch = if decorator.catches == NONE {
                    Catch { all: true, ..Catch::default() }
                } else {
                    self.catch_of(scope, decorator.catches)
                };
                spec = spec.union(&MaskSpec::frame([(catch, true)]));
            }
        }
        spec
    }

    pub(super) fn masked(&self, spec: &MaskSpec, error: u32) -> bool {
        masks(self.resolver, self.table, &self.graph.pattern_sets, spec, error)
    }
}

/// Does `spec` remove `error`?
pub(crate) fn masks(
    resolver: &Resolver<'_>,
    table: &ErrorTable,
    pattern_sets: &[Vec<Pattern>],
    spec: &MaskSpec,
    error: u32,
) -> bool {
    if spec.all {
        return true;
    }
    if !spec.frames.is_empty() {
        let class = table.errors.get(error as usize).map_or(NONE, |info| info.class);
        let includes = |catch: &Catch| {
            catch.all
                || (class != NONE && catch.classes.iter().any(|caught| resolver.lin[class as usize].contains(caught)))
        };
        let swallowed = spec
            .frames
            .iter()
            .any(|frame| frame.iter().find(|(catch, _)| includes(catch)).is_some_and(|&(_, swallows)| swallows));
        if swallowed {
            return true;
        }
    }
    spec.patterns.iter().any(|&set| {
        pattern_sets.get(set as usize).is_some_and(|patterns| {
            patterns.iter().any(|pattern| classes::pattern_matches(resolver, table, error, pattern))
        })
    })
}

/// Every interned mask as a bit set over the error table, `words` `u64`s each. `None` when the budget ran out.
pub(crate) fn mask_bits(
    resolver: &Resolver<'_>,
    table: &ErrorTable,
    graph: &Graph,
    words: usize,
    budget: &Budget,
) -> Option<Vec<u64>> {
    let mut bits = vec![0u64; graph.masks.len() * words];
    for (index, spec) in graph.masks.iter().enumerate().skip(1) {
        let row = &mut bits[index * words..(index + 1) * words];
        if spec.all {
            row.fill(u64::MAX);
            continue;
        }
        for error in 0..table.errors.len() {
            if budget.expired() {
                return None;
            }
            if masks(resolver, table, &graph.pattern_sets, spec, error as u32) {
                row[error / 64] |= 1 << (error % 64);
            }
        }
    }
    Some(bits)
}
