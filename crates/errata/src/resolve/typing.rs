//! Typing: call results, annotations (aliases, unions, `type[…]`) and annotation-shaped values (spec 4.6).

use smallvec::SmallVec;

use crate::scan::facts::{NONE, Node, NodeId};

use super::{MAX_DEPTH, Resolver, Scope, Target, Targets, push_unique};

impl Resolver<'_> {
    /// A module- or class-level value that can only be a type alias: a subscript (`Annotated[…]`, `Optional[…]`,
    /// `list[…]`) or a union (`A | B`). Anything else is evaluated as a value.
    pub(super) fn is_annotation_shaped(&self, file: u32, node: NodeId) -> bool {
        matches!(self.node(file, node), Node::Subscript(..) | Node::BitOr(..))
    }

    pub(super) fn call_result(&mut self, scope: Scope, callee: Target, call: u32, depth: u32, out: &mut Targets) {
        match callee {
            Target::Class(class) => push_unique(out, Target::Instance { class, exact: false }),
            Target::Declared { class, is_type: true } => push_unique(out, Target::Declared { class, is_type: false }),
            Target::Func { func, ctx, .. } => {
                let returns = self.program.func(func).returns;
                if returns != NONE {
                    let annotation_scope = self.annotation_scope(func, ctx);
                    self.annotation(annotation_scope, returns, depth + 1, out);
                }
            }
            Target::External(path) => match self.strings.get(path) {
                "super" => {
                    let after = if scope.func == NONE { NONE } else { self.program.owner[scope.func as usize] };
                    if after != NONE {
                        let ctx = if scope.ctx == NONE { after } else { scope.ctx };
                        push_unique(out, Target::Super { ctx, after });
                    }
                }
                "type" => {
                    let file = &self.program.files[scope.file as usize];
                    let Some(record) = file.call(call) else { return };
                    let Some(first) = file.call_args(record).first().copied() else { return };
                    if !first.keyword.is_none() {
                        return;
                    }
                    let mut values = Targets::new();
                    self.eval(scope, first.value, depth + 1, &mut values);
                    for value in values {
                        match value {
                            Target::Instance { class, .. } => push_unique(out, Target::Class(class)),
                            Target::Declared { class, is_type: false } => {
                                push_unique(out, Target::Declared { class, is_type: true });
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }

    /// Types an annotation denotes: instances of scanned classes (classes for `type[C]`).
    pub(crate) fn annotation(&mut self, scope: Scope, node: NodeId, depth: u32, out: &mut Targets) {
        if depth > MAX_DEPTH || node == NONE {
            return;
        }
        match self.node(scope.file, node) {
            Node::Name(_) | Node::Attr(..) => {
                let mut targets = Targets::new();
                self.eval(scope, node, depth + 1, &mut targets);
                for target in targets {
                    match target {
                        Target::Class(class) => push_unique(out, Target::Declared { class, is_type: false }),
                        Target::Alias { file, class_body, node } => {
                            let alias_scope = Scope { file, func: NONE, class_body, ctx: scope.ctx };
                            self.annotation(alias_scope, node, depth + 1, out);
                        }
                        _ => {}
                    }
                }
            }
            Node::Subscript(value, slice) => {
                let mut heads = Targets::new();
                self.eval(scope, value, depth + 1, &mut heads);
                let elements: SmallVec<[NodeId; 4]> = if let Node::Tuple(start, len) = self.node(scope.file, slice) {
                    self.program.files[scope.file as usize].list(start, len).iter().copied().collect()
                } else {
                    smallvec::smallvec![slice]
                };
                for head in heads {
                    match head {
                        Target::Alias { file, class_body, node } => {
                            // A generic alias (`Repo = Repository[T]`, then `Repo[Item]`): its own annotation.
                            let alias_scope = Scope { file, func: NONE, class_body, ctx: scope.ctx };
                            self.annotation(alias_scope, node, depth + 1, out);
                        }
                        Target::External(path) => match self.last_segment(path) {
                            "Optional" | "Union" => {
                                for &element in &elements {
                                    self.annotation(scope, element, depth + 1, out);
                                }
                            }
                            "Annotated" | "Final" | "ClassVar" | "Required" | "NotRequired" | "ReadOnly" => {
                                if let Some(&first) = elements.first() {
                                    self.annotation(scope, first, depth + 1, out);
                                }
                            }
                            "type" | "Type" => {
                                for &element in &elements {
                                    let mut types = Targets::new();
                                    self.annotation(scope, element, depth + 1, &mut types);
                                    for target in types {
                                        if let Target::Declared { class, .. } = target {
                                            push_unique(out, Target::Declared { class, is_type: true });
                                        }
                                    }
                                }
                            }
                            _ => {}
                        },
                        Target::Class(class) => push_unique(out, Target::Declared { class, is_type: false }),
                        _ => {}
                    }
                }
            }
            Node::BitOr(left, right) => {
                self.annotation(scope, left, depth + 1, out);
                self.annotation(scope, right, depth + 1, out);
            }
            _ => {}
        }
    }
}
