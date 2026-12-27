//! What a generic says it needs of its types, for its hover: the tests at the
//! top of its body that a `@compile_error` answers. What its body needs beside
//! that is not listed, since the author did not promise it.

use lilac_ast::{Expr, FuncBody, FuncDecl, Stmt};

use crate::render;

/// One line for each requirement `decl` states, in order.
pub(crate) fn stated(decl: &FuncDecl) -> Vec<String> {
    let Some(FuncBody::Block(body)) = &decl.body else {
        return Vec::new();
    };
    body.stmts.iter().filter_map(requirement).collect()
}

/// The requirement `stmt` states: `if not test { @compile_error("…") }`, or the
/// same as the `else` of `if test { … }`.
fn requirement(stmt: &Stmt) -> Option<String> {
    let Stmt::If {
        cond, then, els, ..
    } = stmt
    else {
        return None;
    };

    if let Some(message) = then.stmts.first().and_then(compile_error) {
        let test = match cond {
            Expr::Not { value, .. } => render::condition(value),
            _ => format!("not {}", render::operand_of_not(cond)),
        };
        return Some(line(&test, &message));
    }

    let message = match els.as_deref()? {
        Stmt::Block(block) => compile_error(block.stmts.first()?)?,
        other => compile_error(other)?,
    };
    Some(line(&render::condition(cond), &message))
}

fn line(test: &str, message: &str) -> String {
    format!("compiles only where `{test}`: {message}")
}

/// The message of the statement `@compile_error("…")`.
fn compile_error(stmt: &Stmt) -> Option<String> {
    let Stmt::ExprStmt(Expr::Call { callee, args, .. }) = stmt else {
        return None;
    };
    match (&**callee, args.as_slice()) {
        (Expr::Ident(name, _), [Expr::Str(message, _)]) if name == "@compile_error" => {
            Some(String::from_utf8_lossy(message).into_owned())
        }
        _ => None,
    }
}
