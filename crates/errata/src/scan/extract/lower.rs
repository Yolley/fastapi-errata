//! Expression lowering: AST expressions into [`Node`]s and call records, with depth budgets.

use ruff_python_ast::{self as ast, Expr};
use ruff_text_size::Ranged;
use smallvec::SmallVec;

use crate::resolve::intern::Sym;
use crate::scan::facts::{Arg, CallRec, LocalId, Node, NodeId};

use super::{ARG_BUDGET, Extractor, MAX_CONSTANT_STRING, MAX_STRING_ANNOTATION};

impl Extractor<'_> {
    pub(super) fn push(&mut self, node: Node) -> NodeId {
        self.facts.nodes.push(node);
        self.facts.nodes.len() as NodeId - 1
    }

    fn push_list(&mut self, items: &[NodeId]) -> (u32, u32) {
        let start = self.facts.lists.len() as u32;
        self.facts.lists.extend_from_slice(items);
        (start, items.len() as u32)
    }

    /// Lower an expression. `annotation` parses string literals as type expressions.
    pub(super) fn lower(&mut self, expr: &Expr, budget: u32, annotation: bool) -> NodeId {
        if budget == 0 {
            self.truncations += 1;
            return self.push(Node::Other);
        }
        let next = budget - 1;
        let node = match expr {
            Expr::Name(name) => Node::Name(self.intern(name.id.as_str())),
            Expr::Attribute(attribute) => {
                let value = self.lower(&attribute.value, next, annotation);
                Node::Attr(value, self.intern(attribute.attr.as_str()))
            }
            Expr::Call(call) => Node::Call(self.lower_call(call, next)),
            Expr::StringLiteral(literal) => {
                if annotation {
                    return self.lower_string_annotation(literal.value.to_str(), next);
                }
                let text = literal.value.to_str();
                if text.len() > MAX_CONSTANT_STRING { Node::Other } else { Node::Str(self.intern(text)) }
            }
            Expr::NumberLiteral(number) => match &number.value {
                ast::Number::Int(int) => int.as_i32().map_or(Node::Other, Node::Int),
                _ => Node::Other,
            },
            Expr::If(branch) => {
                let body = self.lower(&branch.body, next, annotation);
                let orelse = self.lower(&branch.orelse, next, annotation);
                let (start, len) = self.push_list(&[body, orelse]);
                Node::Alt(start, len)
            }
            Expr::BoolOp(operation) => {
                let items: SmallVec<[NodeId; 4]> =
                    operation.values.iter().take(32).map(|value| self.lower(value, next, annotation)).collect();
                let (start, len) = self.push_list(&items);
                Node::Alt(start, len)
            }
            Expr::Await(value) => Node::Await(self.lower(&value.value, next, annotation)),
            Expr::Subscript(subscript) => {
                let value = self.lower(&subscript.value, next, annotation);
                let slice = self.lower(&subscript.slice, next, annotation);
                Node::Subscript(value, slice)
            }
            Expr::Tuple(ast::ExprTuple { elts, .. }) | Expr::List(ast::ExprList { elts, .. }) => {
                let items: SmallVec<[NodeId; 4]> =
                    elts.iter().take(32).map(|value| self.lower(value, next, annotation)).collect();
                let (start, len) = self.push_list(&items);
                Node::Tuple(start, len)
            }
            Expr::BinOp(operation) if operation.op == ast::Operator::BitOr => {
                let left = self.lower(&operation.left, next, annotation);
                let right = self.lower(&operation.right, next, annotation);
                Node::BitOr(left, right)
            }
            Expr::NoneLiteral(_) => Node::NoneLit,
            Expr::Named(named) => return self.lower(&named.value, next, annotation),
            _ => Node::Other,
        };
        self.push(node)
    }

    fn lower_string_annotation(&mut self, text: &str, budget: u32) -> NodeId {
        if text.len() > MAX_STRING_ANNOTATION || text.bytes().filter(|byte| matches!(byte, b'(' | b'[')).count() > 32 {
            return self.push(Node::Other);
        }
        match ruff_python_parser::parse_expression(text) {
            Ok(parsed) => self.lower(parsed.expr(), budget, true),
            Err(_) => self.push(Node::Other),
        }
    }

    pub(super) fn lower_call(&mut self, call: &ast::ExprCall, budget: u32) -> LocalId {
        let key = std::ptr::from_ref(call) as usize;
        if let Some(&id) = self.lowered_calls.get(&key) {
            return id;
        }
        let truncations = self.truncations;
        let id = self.lower_call_uncached(call, budget);
        if self.truncations == truncations {
            self.lowered_calls.insert(key, id);
        }
        id
    }

    fn lower_call_uncached(&mut self, call: &ast::ExprCall, budget: u32) -> LocalId {
        let callee = self.lower(&call.func, budget, false);
        let argument_budget = budget.min(ARG_BUDGET);
        let mut args: SmallVec<[Arg; 4]> = SmallVec::new();
        for arg in &call.arguments.args {
            if matches!(arg, Expr::Starred(_)) {
                continue;
            }
            let value = self.lower(arg, argument_budget, false);
            args.push(Arg { keyword: Sym::NONE, value });
        }
        for keyword in &call.arguments.keywords {
            let Some(name) = &keyword.arg else { continue };
            let name = self.intern(name.as_str());
            let value = self.lower(&keyword.value, argument_budget, false);
            args.push(Arg { keyword: name, value });
        }
        let args_start = self.facts.args.len() as u32;
        self.facts.args.extend_from_slice(&args);
        let line = self.line(call.start());
        self.facts.calls.push(CallRec { callee, args_start, args_len: args.len() as u32, line });
        self.facts.calls.len() as LocalId - 1
    }
}
