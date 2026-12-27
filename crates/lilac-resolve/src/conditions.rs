//! Top-level conditionals (SPEC §6 "Conditional items"): an `if` chain or
//! `match` over items whose condition is constant.
//!
//! The items of every arm are defined, and each [`Def`](crate::Def) says
//! which [`Arm`] it is in. An item exists (a name finds it, a hook is
//! called, a `using` imports) only once its arm is live. Nothing is at first:
//! the type checker evaluates each open condition's selector and says what
//! it found ([`Resolved::decide`]), which may open the conditions inside the
//! arm it picks.

use std::sync::Arc;

use lilac_ast::{ArmTest, Conditional, Expr, MatchArm, MatchArmBody, Stmt};
use lilac_error::Diags;
use lilac_span::hash::HashMap;
use lilac_span::{FileId, Span};

use crate::{DefKind, Resolved};

/// Identity of one top-level conditional: an index into
/// [`Resolved::conditions`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ConditionId(pub usize);

/// Identity of one arm of a conditional.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ArmId(pub(crate) usize);

/// One top-level conditional.
#[derive(Clone, Debug)]
pub struct Condition {
    /// The file it is in.
    pub file: FileId,
    /// Its span.
    pub span: Span,
    /// The arm of another conditional it is in.
    pub parent: Option<ArmId>,
    /// An `if` or `match` value over its tests: the index of the arm whose
    /// test holds first, else the number of arms (the `else`'s index).
    pub selector: Expr,
    /// The spans of what decides it: the conditions, or the scrutinee and
    /// the patterns.
    pub tests: Vec<Span>,
    /// Its arms in order, then its `else`, if any.
    pub arms: Vec<ArmId>,
    /// Whether [`Resolved::decide`] was told its arm, or that it has none.
    pub decided: bool,
}

/// One arm of a conditional.
#[derive(Clone, Copy, Debug)]
pub struct Arm {
    /// The conditional it is an arm of.
    pub condition: ConditionId,
    /// What its items span; `None` when it has none.
    pub span: Option<Span>,
    /// Its conditional picks it, and the arm holding that one is live too.
    pub live: bool,
}

/// What became of every conditional of a program ([`Resolved::decisions`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decisions {
    /// By condition, whether it was decided.
    decided: Vec<bool>,
    /// By arm, whether it is live.
    live: Vec<bool>,
}

impl Resolved {
    /// What became of every conditional, for a program that declares the same.
    #[must_use]
    pub fn decisions(&self) -> Decisions {
        Decisions {
            decided: self.conditions.iter().map(|cond| cond.decided).collect(),
            live: self.arms.iter().map(|arm| arm.live).collect(),
        }
    }

    pub(crate) fn take_decisions(&mut self, decisions: &Decisions) {
        for (condition, decided) in self.conditions.iter_mut().zip(&decisions.decided) {
            condition.decided = *decided;
        }
        for (arm, live) in self.arms.iter_mut().zip(&decisions.live) {
            arm.live = *live;
        }
    }

    /// Whether what is declared in `arm` exists (`None`: in no conditional).
    #[must_use]
    pub fn arm_is_live(&self, arm: Option<ArmId>) -> bool {
        arm.is_none_or(|arm| self.arms[arm.0].live)
    }

    /// The conditionals to decide now: undecided, in no arm but live ones.
    #[must_use]
    pub fn open_conditions(&self) -> Vec<ConditionId> {
        self.conditions
            .iter()
            .enumerate()
            .filter(|(_, condition)| !condition.decided && self.arm_is_live(condition.parent))
            .map(|(index, _)| ConditionId(index))
            .collect()
    }

    /// Decides open conditionals: each one's arm by index (`None`, or the
    /// index of an `else` there is none of: no arm). Names are then looked up
    /// among what is live, and what depends on that (`E020`, `E054`,
    /// `E055`) is reported once no conditional is open.
    pub fn decide(&mut self, decisions: &HashMap<ConditionId, Option<usize>>, diags: &mut Diags) {
        for (id, arm) in decisions {
            let condition = &mut self.conditions[id.0];
            condition.decided = true;
            if let Some(arm) = arm.and_then(|arm| condition.arms.get(arm)) {
                self.arms[arm.0].live = true;
            }
        }
        self.settle(diags);
    }

    /// Every arm of every conditional, an outer one before those inside it.
    pub fn arms(&self) -> impl Iterator<Item = (ArmId, &Arm)> {
        let arms = self.arms.iter().enumerate();
        arms.map(|(index, arm)| (ArmId(index), arm))
    }

    /// The arm `id` names.
    #[must_use]
    pub fn arm(&self, id: ArmId) -> &Arm {
        &self.arms[id.0]
    }

    /// Picks `arm` whatever its condition says, and the arms it is inside.
    /// For a program whose conditionals are still undecided.
    pub fn force(&mut self, arm: ArmId, diags: &mut Diags) {
        let mut next = Some(arm);
        while let Some(arm) = next {
            self.arms[arm.0].live = true;
            let condition = &mut self.conditions[self.arms[arm.0].condition.0];
            condition.decided = true;
            next = condition.parent;
        }
        self.settle(diags);
    }

    /// Gives the constant `path` (`@builtin.Target.os`) another value.
    pub fn set_constant(&mut self, path: &str, new: Arc<Expr>) {
        let Some(id) = self.lookup_path(path) else {
            return;
        };
        if let DefKind::Const { value, .. } = &mut self.defs[id.0 as usize].kind {
            *value = new;
        }
    }

    /// Whether an arm that is not live declares a top-level `name`.
    #[must_use]
    pub fn declared_in_dead_arm(&self, name: &str) -> bool {
        self.declared.items.iter().any(|id| {
            let def = self.def(*id);
            def.name == name && !self.arm_is_live(def.arm)
        })
    }

    /// Binds names to what is live, reporting only when nothing is open.
    pub(crate) fn settle(&mut self, diags: &mut Diags) {
        if self.open_conditions().is_empty() {
            self.bind(diags);
        } else {
            self.bind(&mut Diags::new());
        }
    }
}

/// [`Condition::selector`] of `conditional`.
pub(crate) fn selector(conditional: &Conditional, span: Span) -> Expr {
    let index = |at: usize, span: Span| Expr::Number(at.to_string(), span);
    let fallback = index(conditional.arms.len(), span);
    match &conditional.scrutinee {
        None => conditional
            .arms
            .iter()
            .enumerate()
            .rev()
            .fold(fallback, |els, (at, arm)| {
                let ArmTest::If(cond) = &arm.test else {
                    return els;
                };
                Expr::IfValue {
                    cond: Box::new(cond.clone()),
                    captures: Vec::new(),
                    else_captures: Vec::new(),
                    then: Box::new(index(at, cond.span())),
                    els: Box::new(els),
                    span,
                }
            }),
        Some(scrutinee) => Expr::MatchValue {
            scrutinee: Box::new(scrutinee.clone()),
            arms: conditional
                .arms
                .iter()
                .enumerate()
                .filter_map(|(at, arm)| {
                    let ArmTest::Pattern(pattern, pattern_span) = &arm.test else {
                        return None;
                    };
                    Some(MatchArm {
                        pattern: pattern.clone(),
                        capture: None,
                        body: MatchArmBody::Inline(Box::new(Stmt::ExprStmt(index(
                            at,
                            *pattern_span,
                        )))),
                        span: arm.span,
                    })
                })
                .collect(),
            els: Some(Box::new(fallback)),
            span,
        },
    }
}
