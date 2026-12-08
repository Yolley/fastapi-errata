//! Merge per-file facts into one [`Program`]: one global interner, dense global ids for functions and classes,
//! and the module table.
//!
//! Files are merged in discovery order (sorted paths), never in completion order, so every id and therefore
//! the output is independent of thread count and file-system order.

use rustc_hash::{FxHashMap, FxHashSet};

use crate::resolve::intern::{Interner, Sym};
use crate::scan::facts::{Bind, ClassFacts, FileFacts, FuncFacts, NONE, Node};

/// Global function id.
pub(crate) type FuncId = u32;
/// Global class id.
pub(crate) type ClassId = u32;

#[derive(Debug)]
pub(crate) struct Program {
    pub(crate) files: Vec<FileFacts>,
    /// Diagnostic path of each file.
    pub(crate) paths: Vec<String>,
    /// Global function id → (file, local id).
    pub(crate) funcs: Vec<(u32, u32)>,
    pub(crate) func_base: Vec<u32>,
    /// Global class id → (file, local id).
    pub(crate) classes: Vec<(u32, u32)>,
    pub(crate) class_base: Vec<u32>,
    /// Module name → file.
    pub(crate) modules: FxHashMap<Sym, u32>,
    /// Proper prefixes of module names that are not themselves files (namespace packages).
    pub(crate) namespaces: FxHashSet<Sym>,
    /// Class that owns each function: the class whose body defines it, or the owner of its enclosing function.
    pub(crate) owner: Vec<ClassId>,
    /// Functions defined directly inside each function (not methods of classes defined there).
    pub(crate) nested: Vec<Vec<FuncId>>,
}

impl Program {
    /// Merge `files` (in order) into a program, re-interning every name into `strings`.
    pub(crate) fn merge(files: Vec<FileFacts>, paths: Vec<String>, strings: &mut Interner) -> Self {
        let mut program = Program {
            files: Vec::with_capacity(files.len()),
            paths,
            funcs: Vec::new(),
            func_base: Vec::with_capacity(files.len()),
            classes: Vec::new(),
            class_base: Vec::with_capacity(files.len()),
            modules: FxHashMap::default(),
            namespaces: FxHashSet::default(),
            owner: Vec::new(),
            nested: Vec::new(),
        };
        let mut remap: Vec<Sym> = Vec::new();
        for (index, mut file) in files.into_iter().enumerate() {
            remap.clear();
            remap.extend(file.strings.iter().map(|(_, text)| strings.intern(text)));
            remap_file(&mut file, &remap);
            file.strings = Interner::default();
            let file_index = index as u32;
            program.func_base.push(program.funcs.len() as u32);
            program.class_base.push(program.classes.len() as u32);
            program.funcs.extend((0..file.functions.len() as u32).map(|local| (file_index, local)));
            program.classes.extend((0..file.classes.len() as u32).map(|local| (file_index, local)));
            program.modules.insert(file.module, file_index);
            program.files.push(file);
        }
        let mut prefix = String::new();
        let module_names: Vec<Sym> = program.files.iter().map(|file| file.module).collect();
        for module in module_names {
            let name = strings.get(module).to_owned();
            prefix.clear();
            for (position, _) in name.match_indices('.') {
                prefix.clear();
                prefix.push_str(&name[..position]);
                let sym = strings.intern(&prefix);
                if !program.modules.contains_key(&sym) {
                    program.namespaces.insert(sym);
                }
            }
        }
        program.compute_owners();
        program
    }

    fn compute_owners(&mut self) {
        let count = self.funcs.len();
        self.owner = vec![NONE; count];
        self.nested = vec![Vec::new(); count];
        for id in 0..count as FuncId {
            let (file, _) = self.funcs[id as usize];
            let function = self.func(id);
            let parent = function.parent;
            let class = function.class;
            let base = self.class_base[file as usize];
            self.owner[id as usize] = if class != NONE {
                base + class
            } else if parent != NONE {
                // Parents are defined before their nested functions, so their owner is already known.
                self.owner[(self.func_base[file as usize] + parent) as usize]
            } else {
                NONE
            };
            if parent != NONE && class == NONE {
                self.nested[(self.func_base[file as usize] + parent) as usize].push(id);
            }
        }
    }

    pub(crate) fn func(&self, id: FuncId) -> &FuncFacts {
        let (file, local) = self.funcs[id as usize];
        &self.files[file as usize].functions[local as usize]
    }

    pub(crate) fn func_file(&self, id: FuncId) -> u32 {
        self.funcs[id as usize].0
    }

    pub(crate) fn class(&self, id: ClassId) -> &ClassFacts {
        let (file, local) = self.classes[id as usize];
        &self.files[file as usize].classes[local as usize]
    }

    pub(crate) fn class_file(&self, id: ClassId) -> u32 {
        self.classes[id as usize].0
    }

    /// Global id of a file-local function / class reference.
    pub(crate) fn global_func(&self, file: u32, local: u32) -> FuncId {
        if local == NONE { NONE } else { self.func_base[file as usize] + local }
    }

    pub(crate) fn global_class(&self, file: u32, local: u32) -> ClassId {
        if local == NONE { NONE } else { self.class_base[file as usize] + local }
    }

    /// The function whose body lexically encloses `id`, as a global id.
    pub(crate) fn parent_func(&self, id: FuncId) -> FuncId {
        self.global_func(self.func_file(id), self.func(id).parent)
    }

    /// The class whose body defines `id` directly, as a global id.
    pub(crate) fn defining_class(&self, id: FuncId) -> ClassId {
        self.global_class(self.func_file(id), self.func(id).class)
    }
}

fn remap_sym(sym: &mut Sym, remap: &[Sym]) {
    if !sym.is_none() {
        *sym = remap.get(sym.index()).copied().unwrap_or(Sym::NONE);
    }
}

fn remap_bind(bind: &mut Bind, remap: &[Sym]) {
    match bind {
        Bind::Module(module) => remap_sym(module, remap),
        Bind::From(module, name) => {
            remap_sym(module, remap);
            remap_sym(name, remap);
        }
        Bind::Func(_) | Bind::Class(_) | Bind::Value(_) | Bind::Annot(_) | Bind::Unknown => {}
    }
}

fn remap_bindings(list: &mut [(Sym, Bind)], remap: &[Sym]) {
    for (name, bind) in list.iter_mut() {
        remap_sym(name, remap);
        remap_bind(bind, remap);
    }
    list.sort_by_key(|(name, _)| *name);
}

fn remap_file(file: &mut FileFacts, remap: &[Sym]) {
    remap_sym(&mut file.module, remap);
    for node in &mut file.nodes {
        match node {
            Node::Name(sym) | Node::Str(sym) | Node::Attr(_, sym) => remap_sym(sym, remap),
            _ => {}
        }
    }
    for arg in &mut file.args {
        remap_sym(&mut arg.keyword, remap);
    }
    remap_bindings(&mut file.bindings, remap);
    for star in &mut file.stars {
        remap_sym(star, remap);
    }
    for function in &mut file.functions {
        remap_sym(&mut function.qualname, remap);
        remap_sym(&mut function.name, remap);
        for param in &mut function.params {
            remap_sym(&mut param.name, remap);
        }
        remap_bindings(&mut function.locals, remap);
        for global in &mut function.globals {
            remap_sym(global, remap);
        }
        for (attr, _, _) in &mut function.self_attrs {
            remap_sym(attr, remap);
        }
    }
    for class in &mut file.classes {
        remap_sym(&mut class.qualname, remap);
        remap_sym(&mut class.name, remap);
        remap_bindings(&mut class.members, remap);
    }
}
