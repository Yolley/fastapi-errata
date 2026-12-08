//! Graph nodes: creation, the roots of the worklist, and processing one node into direct errors and edges.

use rustc_hash::FxHashSet;
use smallvec::SmallVec;

use crate::model::Stats;
use crate::pipeline::Stop;
use crate::resolve::intern::Sym;
use crate::resolve::link::{ClassId, FuncId};
use crate::resolve::{Callee, Scope};
use crate::scan::facts::{Bind, NONE};

use super::{Builder, DirectSource, Edge, GraphNode, MAX_EDGES, RaiseItem, max_nodes};

impl Builder<'_, '_> {
    fn node(&mut self, func: FuncId, ctx: ClassId) -> u32 {
        let owner = self.resolver.program.owner[func as usize];
        let ctx = if ctx == NONE { owner } else { ctx };
        if let Some(&index) = self.graph.node_index.get(&(func, ctx)) {
            return index;
        }
        let emit = ctx == owner || {
            let defining = self.resolver.program.defining_class(func);
            defining != NONE
                && ctx != NONE
                && self.resolver.find_method(ctx, self.resolver.program.func(func).name) == Some(func)
        };
        let index = self.graph.nodes.len() as u32;
        if self.graph.nodes.len() >= max_nodes() && self.stop.is_none() {
            self.stop = Some(Stop::Limit(format!(
                "the call graph has more than {} functions (methods × the classes that expose them)",
                max_nodes()
            )));
        }
        self.graph.nodes.push(GraphNode { func, ctx, emit });
        self.graph.direct.push(SmallVec::new());
        self.graph.pragma.push(0);
        if let Some(sources) = &mut self.graph.sources {
            sources.push(Vec::new());
        }
        self.graph.node_index.insert((func, ctx), index);
        index
    }

    /// Every function in its own class, then every inherited method in each class that exposes it.
    pub(super) fn roots(&mut self) {
        let program = self.resolver.program;
        for func in 0..program.funcs.len() as FuncId {
            self.node(func, program.owner[func as usize]);
        }
        for class in 0..program.classes.len() as ClassId {
            if self.stop.is_some() || self.budget.expired() {
                self.stop.get_or_insert(Stop::Timeout);
                return;
            }
            let lin = self.resolver.lin[class as usize].clone();
            let mut seen: FxHashSet<Sym> = FxHashSet::default();
            for &ancestor in &lin[1..] {
                let file = program.class_file(ancestor);
                for &(name, bind) in &program.class(ancestor).members {
                    if let Bind::Func(local) = bind
                        && seen.insert(name)
                    {
                        let func = program.global_func(file, local);
                        if self.resolver.find_method(class, name) == Some(func) {
                            self.node(func, class);
                        }
                    }
                }
            }
        }
    }

    pub(super) fn add_direct(&mut self, node: u32, error: u32, line: u32, via: FuncId) {
        let direct = &mut self.graph.direct[node as usize];
        if !direct.contains(&error) {
            direct.push(error);
        }
        if let Some(sources) = &mut self.graph.sources {
            sources[node as usize].push(DirectSource { error, line, via_parameter_of: via });
        }
    }

    pub(super) fn process(&mut self, node: u32, stats: &mut Stats) {
        let GraphNode { func, ctx, .. } = self.graph.nodes[node as usize];
        let program = self.resolver.program;
        let file = program.func_file(func);
        let facts = program.func(func);
        let scope = Scope { file, func, class_body: NONE, ctx };
        let is_default = ctx == program.owner[func as usize];
        let specs = self.frame_specs(scope);
        let frame_masks: SmallVec<[u32; 8]> = specs.iter().map(|spec| self.intern_mask(spec.clone())).collect();

        let mut own = self.decorator_spec(func, ctx);
        if let Some(spec) = self.pragma_spec(file, facts.line) {
            own = own.union(&spec);
        }
        self.graph.pragma[node as usize] = self.intern_mask(own);

        for site in &facts.raises {
            if site.reraise {
                continue;
            }
            let pragma = self.pragma_spec(file, site.line);
            if pragma.as_ref().is_some_and(|spec| spec.all) {
                continue;
            }
            let mut spec = specs.get(site.guard as usize).cloned().unwrap_or_default();
            if let Some(pragma) = pragma {
                spec = spec.union(&pragma);
            }
            let mut items = SmallVec::new();
            self.raise_items(scope, site.expr, site.line, 0, &mut items);
            for item in items {
                if let RaiseItem::Error(error) = item
                    && !self.masked(&spec, error)
                {
                    self.add_direct(node, error, site.line, NONE);
                }
            }
        }

        let files = &program.files;
        for site in &facts.calls {
            if self.budget.expired() {
                self.stop.get_or_insert(Stop::Timeout);
                return;
            }
            let Some(record) = files[file as usize].call(site.call).copied() else { continue };
            let mut callees: SmallVec<[Callee; 4]> = SmallVec::new();
            let resolution = self.resolver.callees(scope, record.callee, &mut callees);
            let mut resolved = resolution.resolved;
            let mut through: SmallVec<[Callee; 4]> = SmallVec::new();
            if resolution.call_through {
                let first = files[file as usize].call_args(&record).iter().find(|arg| arg.keyword.is_none()).copied();
                if let Some(first) = first {
                    resolved |= self.resolver.callees(scope, first.value, &mut through).resolved;
                }
            }
            if is_default && !site.implied {
                stats.call_sites += 1;
                stats.call_sites_resolved += u32::from(resolved);
            }
            let pragma = self.pragma_spec(file, record.line);
            if pragma.as_ref().is_some_and(|spec| spec.all) {
                continue;
            }
            if callees.is_empty() && through.is_empty() {
                continue;
            }
            let frame_mask = frame_masks.get(site.guard as usize).copied().unwrap_or(0);
            let mask = match &pragma {
                None => frame_mask,
                Some(pragma) => {
                    let spec = specs.get(site.guard as usize).cloned().unwrap_or_default().union(pragma);
                    self.intern_mask(spec)
                }
            };
            for callee in callees.iter().chain(&through) {
                let to = self.node(callee.func, callee.ctx);
                self.graph.edges.push(Edge { from: node, to, mask, line: record.line });
            }
            if self.graph.edges.len() > MAX_EDGES {
                self.stop.get_or_insert(Stop::Limit(format!("the call graph has more than {MAX_EDGES} call edges")));
                return;
            }
            for &callee in &callees {
                self.raising_arguments(node, scope, &record, callee, mask);
            }
        }

        // A function is assumed to call every function defined directly inside it.
        for &nested in &program.nested[func as usize] {
            let to = self.node(nested, ctx);
            self.graph.edges.push(Edge { from: node, to, mask: 0, line: program.func(nested).line });
        }
    }
}
