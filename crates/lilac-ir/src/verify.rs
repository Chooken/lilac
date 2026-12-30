//! Checking a module: the verifier, and the checks of what stays live
//! after dead-code elimination (`@compile_error`, 128-bit floats).

use lilac_error::{codes, Diagnostic, Diags, ErrorGuaranteed};
use lilac_span::hash::{HashMap, HashSet};
use lilac_span::Span;
use lilac_target::Scalar;

use crate::dce::fields_behind;
use crate::print::print_op;
use crate::ConvertOp;
use crate::{
    builtin_fields, fields_of, format_template_layout, is_c_abi_type, is_variadic_arg_type,
    size_align, AddressTarget, ArithOp, AtomicOrdering, CallGraph, FieldCalls, LirBlock, LirCallee,
    LirConst, LirExport, LirFunc, LirInst, LirLayout, LirModule, LirOperand, LirTerm, LirTy,
    PlaceName, Reg, Symbol, UnaryOp, VectorOp, LILAC_IR_VERSION,
};

/// How many fields one error names.
const SHOWN_FIELDS: usize = 5;

/// Reports every `@compile_error` site in `module` as `E031`. Run after DCE:
/// a site is an error exactly when its function is reachable. The diagnostic
/// labels both the message literal and the call, and traces every live call
/// site that reaches it ([`CallGraph::trace`], names from `names`). `fields` says
/// which of the calls are for a field, and the error names those.
///
/// # Errors
///
/// Returns [`ErrorGuaranteed`] when at least one site was reported.
pub fn check_live_compile_errors(
    module: &LirModule,
    names: &HashMap<String, String>,
    fields: &FieldCalls,
    diags: &mut Diags,
) -> Result<(), ErrorGuaranteed> {
    let mut graph = None;
    let mut failed = false;
    for func in &module.funcs {
        for site in compile_errors(func) {
            failed = true;
            let graph = graph.get_or_insert_with(|| CallGraph::new(module));
            let trace = graph.trace(func.name.as_str(), site.call_span, names);
            diags.emit(site.diagnostic(graph, func, fields).trace(trace));
        }
    }
    if failed {
        Err(diags.already_reported())
    } else {
        Ok(())
    }
}

/// A `@compile_error` that lowering kept.
pub(crate) struct CompileErrorSite<'a> {
    message: &'a str,
    message_span: Span,
    /// The whole call.
    pub(crate) call_span: Span,
}

impl CompileErrorSite<'_> {
    /// The error it is in `func`, without who calls that.
    pub(crate) fn diagnostic(
        &self,
        graph: &CallGraph,
        func: &LirFunc,
        fields: &FieldCalls,
    ) -> Diagnostic {
        let mut diagnostic = Diagnostic::error(codes::E031, self.message.to_owned())
            .label(self.message_span, true, "message here".to_owned())
            .label(self.call_span, false, "evaluated here".to_owned());
        let about = fields_behind(graph, func.name.as_str(), fields);
        for field in about.iter().take(SHOWN_FIELDS) {
            diagnostic = diagnostic.note(format!("this is about the field {field}"));
        }
        if about.len() > SHOWN_FIELDS {
            let rest = about.len() - SHOWN_FIELDS;
            diagnostic = diagnostic.note(format!("and about {rest} more fields"));
        }
        diagnostic
    }
}

/// Every `@compile_error` in `func`.
pub(crate) fn compile_errors(func: &LirFunc) -> impl Iterator<Item = CompileErrorSite<'_>> {
    let insts = func.blocks.iter().flat_map(|block| &block.insts);
    insts.filter_map(|inst| match inst {
        LirInst::CompileError {
            msg,
            msg_span,
            call_span,
        } => Some(CompileErrorSite {
            message: msg,
            message_span: *msg_span,
            call_span: *call_span,
        }),
        _ => None,
    })
}

/// `E078` for each 128-bit float operation (arithmetic, negation, or an
/// ordered comparison) a reachable user function makes: no supported
/// target has the instructions, and the software routines LLVM would
/// call are not linked. Storing, copying and `==` of an `@fbit128` stay
/// available. Run after DCE, like [`check_live_compile_errors`].
///
/// # Errors
///
/// Returns `Err` after emitting a diagnostic for every such operation.
pub fn check_live_wide_floats(
    module: &LirModule,
    names: &HashMap<String, String>,
    diags: &mut Diags,
) -> Result<(), ErrorGuaranteed> {
    let mut graph = None;
    let mut failed = false;
    for func in module.funcs.iter().filter(|func| !func.is_hidden()) {
        for span in wide_float_operations(func) {
            failed = true;
            let graph = graph.get_or_insert_with(|| CallGraph::new(module));
            let trace = graph.trace(func.name.as_str(), span, names);
            diags.emit(wide_float_error(module, span).trace(trace));
        }
    }
    if failed {
        Err(diags.already_reported())
    } else {
        Ok(())
    }
}

/// The `E078` for the operation at `span`, without who reaches it.
pub(crate) fn wide_float_error(module: &LirModule, span: Span) -> Diagnostic {
    let target = module.target;
    Diagnostic::error(
        codes::E078,
        format!("128-bit float arithmetic is not available on `{target}`"),
    )
    .label(span, true, "an operation on an `@fbit128`".to_owned())
    .help(
        "an `@fbit128` can be stored, copied and compared with `==`; compute in `@fbit64`"
            .to_owned(),
    )
}

/// Where `func` does 128-bit float arithmetic.
pub(crate) fn wide_float_operations(func: &LirFunc) -> Vec<Span> {
    let wide = LirTy::FBit(128);
    let mut spans = Vec::new();
    // An operation makes one or takes one that its block made.
    let mut insts = func.blocks.iter().flat_map(|block| &block.insts);
    if !insts.any(|inst| defined_reg(inst).is_some_and(|(_, ty)| *ty == wide)) {
        return spans;
    }
    for block in &func.blocks {
        // A register lives in its block, so its type is its definition's
        // there.
        let mut types: HashMap<&Reg, &LirTy> = HashMap::default();
        for inst in &block.insts {
            spans.extend(wide_float_operation(inst, &types, &wide));
            if let Some((dst, ty)) = defined_reg(inst) {
                types.insert(dst, ty);
            }
        }
    }
    spans
}

/// Whether `func` holds something the `check_live_*` checks report: it
/// cannot be compiled for the module's target.
pub(crate) fn cannot_compile(func: &LirFunc) -> bool {
    compile_errors(func).next().is_some()
        || (!func.is_hidden() && !wide_float_operations(func).is_empty())
}

/// The span of `inst` when it is float arithmetic on an `@fbit128`
/// (`wide`): an operation, or a conversion to or from one. `types` are
/// the block's registers so far.
fn wide_float_operation(
    inst: &LirInst,
    types: &HashMap<&Reg, &LirTy>,
    wide: &LirTy,
) -> Option<Span> {
    let hit = match inst {
        LirInst::Arith { op, lhs, ty, .. } => {
            let operand = if op.is_comparison() {
                types.get(lhs).copied()
            } else {
                Some(ty)
            };
            op.is_float() && operand == Some(wide)
        }
        LirInst::Unary { op, ty, .. } => op.is_float() && ty == wide,
        LirInst::MulAdd { ty, .. } => ty == wide,
        LirInst::Convert { op, src, ty, .. } => {
            matches!(
                op,
                ConvertOp::IntToFloat
                    | ConvertOp::UintToFloat
                    | ConvertOp::FloatToInt
                    | ConvertOp::FloatToUint
                    | ConvertOp::FloatConvert
            ) && (ty == wide || types.get(src).copied() == Some(wide))
        }
        _ => false,
    };
    hit.then(|| crate::print::inst_span(inst))
}

/// The register `inst` defines and its type, if it defines one.
fn defined_reg(inst: &LirInst) -> Option<(&Reg, &LirTy)> {
    match inst {
        LirInst::CopyReg { dst, ty, .. }
        | LirInst::Const { dst, ty, .. }
        | LirInst::Load { dst, ty, .. }
        | LirInst::Addr { dst, ty, .. }
        | LirInst::AddrFunc { dst, ty, .. }
        | LirInst::AddrGlobal { dst, ty, .. }
        | LirInst::Field { dst, ty, .. }
        | LirInst::Convert { dst, ty, .. }
        | LirInst::FieldAddr { dst, ty, .. }
        | LirInst::ElemAddr { dst, ty, .. }
        | LirInst::Arith { dst, ty, .. }
        | LirInst::Unary { dst, ty, .. }
        | LirInst::MulAdd { dst, ty, .. }
        | LirInst::AtomicLoad { dst, ty, .. }
        | LirInst::AtomicRmw { dst, ty, .. }
        | LirInst::CmpXchg { dst, ty, .. } => Some((dst, ty)),
        LirInst::Vector { dst, ty, .. } => dst.as_ref().map(|dst| (dst, ty)),
        _ => None,
    }
}

/// Verifies a module: every rule failure is a spanned `E070` diagnostic.
/// A `CompileError` node reaching here means the live `@compile_error` check
/// never ran — an internal error (`bug!`), never a user diagnostic.
pub fn verify(module: &LirModule, diags: &mut Diags) -> Result<(), ErrorGuaranteed> {
    let mut verifier = Verifier {
        module,
        diags,
        failed: false,
    };
    verifier.run();
    if verifier.failed {
        Err(verifier.diags.already_reported())
    } else {
        Ok(())
    }
}

pub(crate) struct Verifier<'a> {
    pub(crate) module: &'a LirModule,
    pub(crate) diags: &'a mut Diags,
    pub(crate) failed: bool,
}

/// One register definition: whether it holds a constant (constant branches
/// are an error), and
/// its declared type (so operand widths can be checked).
#[derive(Clone)]
pub(crate) struct RegDef<'a> {
    is_const: bool,
    ty: &'a LirTy,
}

/// Declared places of the function being verified, with their types.
type Places<'a> = HashMap<&'a str, &'a LirTy>;
/// Defined registers of the block being verified.
type Regs<'a> = HashMap<&'a str, RegDef<'a>>;

impl Verifier<'_> {
    fn error(&mut self, msg: String, span: Span) {
        self.failed = true;
        self.diags.emit(Diagnostic::error(codes::E070, msg).label(
            span,
            true,
            "invalid IR here".to_owned(),
        ));
    }

    fn run(&mut self) {
        if self.module.version != LILAC_IR_VERSION {
            self.error(
                format!(
                    "unsupported IR version `{}` (want `{LILAC_IR_VERSION}`)",
                    self.module.version
                ),
                Span::dummy(),
            );
            return;
        }
        self.verify_layouts();
        self.verify_globals();
        self.verify_symbols();
        self.verify_formats();
        let mut seen: HashSet<&str> = HashSet::default();
        for func in &self.module.funcs {
            if !seen.insert(func.name.as_str()) {
                self.error(format!("duplicate function `{}`", func.name), Span::dummy());
            }
            self.verify_func(func);
        }
        // An export's C symbol is a function too.
        for export in self
            .module
            .funcs
            .iter()
            .filter_map(|func| func.export.as_ref())
        {
            if !seen.insert(export.symbol.as_str()) {
                self.error(
                    format!("duplicate function `{}`", export.symbol),
                    Span::dummy(),
                );
            }
        }
    }

    /// Checks every module layout against `lilac-layout` on the module's
    /// target: each must be exactly what its fields lay out to (offsets,
    /// size and alignment), since lowering and the backends read layouts
    /// and never compute them.
    fn verify_layouts(&mut self) {
        let mut names: Vec<&String> = self.module.layouts.keys().collect();
        names.sort_unstable();
        for name in names {
            let layout = &self.module.layouts[name];
            let expected = LirLayout::new(
                layout.kind,
                layout.members(),
                &self.module.layouts,
                &self.module.target,
            );
            match expected {
                Ok(expected) if expected == *layout => {}
                Ok(expected) => self.error(
                    format!(
                        "layout `#{name}` is not its C layout on `{}`: {}, expected {}",
                        self.module.target,
                        describe_layout(layout),
                        describe_layout(&expected)
                    ),
                    Span::dummy(),
                ),
                Err(error) => self.error(
                    format!(
                        "layout `#{name}` has no layout on `{}`: {error}",
                        self.module.target
                    ),
                    Span::dummy(),
                ),
            }
        }
    }

    /// Checks every global: a known type, initializer runs that are
    /// non-empty, in increasing offset order, not overlapping, and within
    /// the type's size, and addresses in increasing offset order, each a
    /// pointer-aligned slot inside the type that overlaps no run or other
    /// address and names a function or global of the module.
    fn verify_globals(&mut self) {
        let (pointer, pointer_align) = self.module.target.scalar_layout(Scalar::Pointer);
        let funcs: HashSet<&Symbol> = self.module.funcs.iter().map(|func| &func.name).collect();
        let globals: HashSet<&Symbol> = self
            .module
            .globals
            .iter()
            .map(|global| &global.name)
            .collect();
        for global in &self.module.globals {
            let name = global.name.as_str();
            if !self.valid_type(&global.ty) {
                self.error(
                    format!("global `!{name}` has the unknown type `{}`", global.ty),
                    global.span,
                );
                continue;
            }
            let Some(size) = size_align(&self.module.layouts, &global.ty, &self.module.target)
                .map(|sized| sized.size)
            else {
                continue;
            };
            let mut end = 0;
            for (offset, bytes) in &global.init {
                let run_end = u64::try_from(bytes.len())
                    .ok()
                    .and_then(|len| offset.checked_add(len));
                let fits = !bytes.is_empty()
                    && *offset >= end
                    && run_end.is_some_and(|run_end| run_end <= size);
                if !fits {
                    self.error(
                        format!(
                            "global `!{name}`'s initializer run at offset {offset} ({} bytes) is empty, out of order, or past its {size} bytes",
                            bytes.len()
                        ),
                        global.span,
                    );
                    break;
                }
                end = run_end.unwrap_or(size);
            }
            // Runs and addresses are both in offset order, so one walk over
            // the runs finds the one each address could overlap.
            let mut runs = global.init.iter().peekable();
            let mut previous: Option<u64> = None;
            for address in &global.addresses {
                let offset = address.offset;
                let slot_end = offset.checked_add(pointer);
                while runs
                    .next_if(|(start, bytes)| start.saturating_add(bytes.len() as u64) <= offset)
                    .is_some()
                {}
                let overlaps_run = runs
                    .peek()
                    .is_some_and(|(start, _)| slot_end.is_none_or(|slot_end| *start < slot_end));
                let fits = offset % pointer_align == 0
                    && previous.is_none_or(|previous| offset >= previous + pointer)
                    && slot_end.is_some_and(|slot_end| slot_end <= size)
                    && !overlaps_run;
                if !fits {
                    self.error(
                        format!(
                            "global `!{name}`'s address at offset {offset} is misaligned, out of order, overlapping, or past its {size} bytes"
                        ),
                        global.span,
                    );
                    break;
                }
                previous = Some(offset);
                let known = match &address.target {
                    AddressTarget::Func(func) => funcs.contains(func),
                    AddressTarget::Global(other) => globals.contains(other),
                    AddressTarget::Data(other) => {
                        self.module.data.iter().any(|datum| datum.name == *other)
                    }
                };
                if !known {
                    self.error(
                        format!(
                            "global `!{name}`'s address at offset {offset} names the unknown `{}`",
                            address.target
                        ),
                        global.span,
                    );
                }
            }
        }
    }

    /// Checks that each `!` symbol (data, template or global) is defined
    /// once.
    fn verify_symbols(&mut self) {
        let module = self.module;
        let symbols = module
            .data
            .iter()
            .map(|datum| (&datum.name, datum.span))
            .chain(
                module
                    .formats
                    .iter()
                    .map(|format| (&format.name, format.span)),
            )
            .chain(
                module
                    .globals
                    .iter()
                    .map(|global| (&global.name, global.span)),
            );
        let mut seen: HashSet<&str> = HashSet::default();
        for (name, span) in symbols {
            if !seen.insert(name.as_str()) {
                self.error(format!("duplicate symbol `!{}`", name.as_str()), span);
            }
        }
    }

    /// Checks every template: one more piece than holes, a layout the
    /// target can hold, and formatters that are place-ABI functions with
    /// ins `ref #T, ref #W` (one `#W` for the template) and no outs.
    fn verify_formats(&mut self) {
        let module = self.module;
        for format in &module.formats {
            let name = format.name.as_str();
            if format.pieces.len() != format.formats.len() + 1 {
                self.error(
                    format!(
                        "template `!{name}` has {} pieces for {} holes; it needs one more piece than holes",
                        format.pieces.len(),
                        format.formats.len()
                    ),
                    format.span,
                );
            }
            if format_template_layout(format.formats.len(), &module.target).is_none() {
                self.error(
                    format!("template `!{name}` is too large for `{}`", module.target),
                    format.span,
                );
            }
            let mut writer: Option<&LirTy> = None;
            for formatter in &format.formats {
                let Some(found) = module.funcs.iter().find(|func| func.name == *formatter) else {
                    self.error(
                        format!("template `!{name}` names the unknown function `{formatter}`"),
                        format.span,
                    );
                    continue;
                };
                let shape = match found.ins.as_slice() {
                    [(_, value), (_, out)]
                        if value.is_ref()
                            && out.is_ref()
                            && found.outs.is_empty()
                            && !found.uses_c_abi()
                            && !found.variadic =>
                    {
                        Some(out)
                    }
                    _ => None,
                };
                let Some(out) = shape else {
                    self.error(
                        format!(
                            "formatter `{formatter}` in template `!{name}` must take `ref #T, ref #W` and return nothing"
                        ),
                        format.span,
                    );
                    continue;
                };
                match writer {
                    Some(first) if first != out => self.error(
                        format!(
                            "template `!{name}` formats into both `{}` and `{}`",
                            first.strip_ref(),
                            out.strip_ref()
                        ),
                        format.span,
                    ),
                    Some(_) => {}
                    None => writer = Some(out),
                }
            }
        }
    }

    /// Checks `format !t (holes) -> %dst`: a declared template, one
    /// register per hole, each the `ref #T` its formatter takes, and a
    /// `#format_args` destination.
    fn verify_format(
        &mut self,
        template: &Symbol,
        holes: &[Reg],
        dst: &PlaceName,
        span: Span,
        places: &Places,
        regs: &Regs,
    ) {
        let module = self.module;
        match places.get(dst.as_str()) {
            None => self.error(format!("format into undeclared place `{dst}`"), span),
            Some(ty) if **ty != LirTy::format_args() => self.error(
                format!(
                    "format into `{dst}` of type `{ty}`, expected `{}`",
                    LirTy::format_args()
                ),
                span,
            ),
            Some(_) => {}
        }
        let Some(format) = module
            .formats
            .iter()
            .find(|format| format.name == *template)
        else {
            self.error(
                format!("format of undeclared template `!{}`", template.as_str()),
                span,
            );
            return;
        };
        if holes.len() != format.formats.len() {
            self.error(
                format!(
                    "template `!{}` has {} holes, but `format` passes {}",
                    template.as_str(),
                    format.formats.len(),
                    holes.len()
                ),
                span,
            );
            return;
        }
        for (reg, formatter) in holes.iter().zip(&format.formats) {
            let Some(found) = regs.get(reg.as_str()).map(|def| def.ty) else {
                self.error(format!("use of undefined register `{reg}`"), span);
                continue;
            };
            let takes = module
                .funcs
                .iter()
                .find(|func| func.name == *formatter)
                .and_then(|func| func.ins.first())
                .map(|(_, ty)| ty);
            if let Some(takes) = takes.filter(|takes| *takes != found) {
                self.error(
                    format!("hole `{reg}` is `{found}`, but its formatter `{formatter}` takes `{takes}`"),
                    span,
                );
            }
        }
    }

    /// Whether a type is known: a scalar, a pointer to a known type or to
    /// `#unknown` (the opaque `void*`; bare `#unknown` has no size), a
    /// builtin or module layout, or an array of a known type that the target
    /// can hold.
    pub(crate) fn valid_type(&self, ty: &LirTy) -> bool {
        match ty {
            LirTy::Bit(_) | LirTy::BitNative | LirTy::FBit(_) => true,
            LirTy::Ref(inner) => inner.name() == Some("unknown") || self.valid_type(inner),
            LirTy::Vector(..) => ty.is_valid_vector(),
            LirTy::Array(elem, _) => {
                self.valid_type(elem)
                    && size_align(&self.module.layouts, ty, &self.module.target).is_some()
            }
            LirTy::Named(name) => {
                builtin_fields(ty).is_some() || self.module.layouts.contains_key(name)
            }
        }
    }

    fn verify_func<'a>(&mut self, func: &'a LirFunc) {
        if let Some(export) = &func.export {
            self.verify_export(func, export);
        }
        if func.uses_c_abi() && !func.is_extern {
            self.error(
                format!(
                    "only an extern may take the C ABI, but `{}` does",
                    func.name
                ),
                Span::dummy(),
            );
        }
        if func.variadic && !func.is_extern {
            self.error(
                format!("only an extern may be variadic, but `{}` is", func.name),
                Span::dummy(),
            );
        }
        if func.is_extern {
            if !func.blocks.is_empty() {
                self.error(
                    format!("extern `{}` must have no body", func.name),
                    Span::dummy(),
                );
            }
            let mut places: Places<'a> = HashMap::default();
            self.verify_signature(func, &mut places);
            return;
        }
        if func.blocks.is_empty() {
            self.error(
                format!("function `{}` has no blocks", func.name),
                Span::dummy(),
            );
            return;
        }
        let mut places: Places<'a> = HashMap::default();
        self.verify_signature(func, &mut places);
        let mut assigned: HashSet<&str> = HashSet::default();
        let last = func.blocks.len().saturating_sub(1);
        for (index, block) in func.blocks.iter().enumerate() {
            let has_fallthrough = index < last;
            self.verify_block(func, block, &mut places, &mut assigned, has_fallthrough);
        }
        for (place, _) in &func.outs {
            if !assigned.contains(place.as_str()) {
                self.error(
                    format!("out place `{place}` of `{}` is never assigned", func.name),
                    Span::dummy(),
                );
            }
        }
    }

    /// Validates the signature places shared by functions and externs: no
    /// duplicate place names and every `in`/`out` type known.
    /// An export's C signature: one C type per place, at most one out.
    fn verify_export(&mut self, func: &LirFunc, export: &LirExport) {
        if func.is_extern
            || export.ins.len() != func.ins.len()
            || export.outs.len() != func.outs.len()
            || export.outs.len() > 1
        {
            self.error(
                format!(
                    "export `{}` of `{}` does not match its function",
                    export.symbol, func.name
                ),
                Span::dummy(),
            );
        }
        for ty in export.ins.iter().chain(&export.outs) {
            if !is_c_abi_type(ty) {
                self.error(
                    format!("export `{}` has the non-C type `{ty}`", export.symbol),
                    Span::dummy(),
                );
            }
        }
    }

    fn verify_signature<'a>(&mut self, func: &'a LirFunc, places: &mut Places<'a>) {
        for (place, ty) in func.ins.iter().chain(func.outs.iter()) {
            if places.insert(place.as_str(), ty).is_some() {
                self.error(
                    format!("duplicate place `{place}` in `{}`", func.name),
                    Span::dummy(),
                );
            }
            if !self.valid_type(ty) {
                self.error(format!("unknown type `{ty}`"), Span::dummy());
            }
        }
    }

    fn verify_block<'a>(
        &mut self,
        func: &'a LirFunc,
        block: &'a LirBlock,
        places: &mut Places<'a>,
        assigned: &mut HashSet<&'a str>,
        has_fallthrough: bool,
    ) {
        let mut regs: Regs = HashMap::default();
        for inst in &block.insts {
            self.verify_inst(func, inst, places, &mut regs, assigned);
        }
        self.verify_term(func, &block.term, &regs, has_fallthrough);
    }

    #[allow(clippy::too_many_lines)]
    fn verify_inst<'a>(
        &mut self,
        func: &LirFunc,
        inst: &'a LirInst,
        places: &mut Places<'a>,
        regs: &mut Regs<'a>,
        assigned: &mut HashSet<&'a str>,
    ) {
        match inst {
            LirInst::CopyReg { src, dst, ty, span } => {
                self.check_operand(src, regs, places, *span, func);
                self.check_type(ty, *span);
                self.define_reg(regs, dst, ty, false, *span, func);
            }
            LirInst::CopyPlace { src, dst, span } => {
                self.check_operand(src, regs, places, *span, func);
                self.check_copy_place(src, dst, places, regs, *span, func);
                assigned.insert(dst.as_str());
            }
            LirInst::CopyDeref { src, dst, span } => {
                self.check_copy_deref(src, dst, places, *span, func);
                assigned.insert(dst.as_str());
            }
            LirInst::Const {
                dst,
                value,
                ty,
                span,
            } => {
                self.check_const(value, ty, *span);
                self.check_type(ty, *span);
                self.define_reg(regs, dst, ty, true, *span, func);
            }
            LirInst::Load { .. } | LirInst::Addr { .. } => {
                self.verify_mem_op(func, inst, places, regs);
            }
            LirInst::AddrFunc {
                func: target,
                dst,
                ty,
                span,
            } => {
                self.check_addr_func(target, ty, *span);
                self.define_reg(regs, dst, ty, false, *span, func);
            }
            LirInst::AddrGlobal {
                global,
                dst,
                ty,
                span,
            } => {
                self.check_addr_global(global, ty, *span);
                self.define_reg(regs, dst, ty, false, *span, func);
            }
            LirInst::Call {
                func: callee,
                ins,
                outs,
                span,
            } => {
                self.check_call_target(callee, ins, outs, places, *span, regs);
                self.track_call_places(places, assigned, ins, outs, *span);
            }
            LirInst::Field {
                obj,
                name,
                idx,
                dst,
                ty,
                span,
            } => {
                match places.get(obj.as_str()).copied() {
                    Some(owner_ty) => self.check_field_layout(owner_ty, name, *idx, ty, *span),
                    None => self.error(format!("field of undeclared place `{obj}`"), *span),
                }
                self.define_reg(regs, dst, ty, false, *span, func);
            }
            LirInst::Alloca { ty, place, span } => {
                self.check_type(ty, *span);
                if places.insert(place.as_str(), ty).is_some() {
                    self.error(
                        format!("duplicate place `{place}` in `{}`", func.name),
                        *span,
                    );
                }
            }
            LirInst::Drop { place, span } => {
                if !places.contains_key(place.as_str()) {
                    self.error(
                        format!("drop of undeclared place `{place}` in `{}`", func.name),
                        *span,
                    );
                }
            }
            LirInst::Arith {
                op,
                lhs,
                rhs,
                dst,
                ty,
                span,
            } => {
                for reg in [lhs, rhs] {
                    if !regs.contains_key(reg.as_str()) {
                        self.error(format!("use of undefined register `{reg}`"), *span);
                    }
                }
                self.check_arith_width(op, ty, lhs, rhs, regs, *span);
                self.define_reg(regs, dst, ty, false, *span, func);
            }
            LirInst::Unary {
                op,
                src,
                dst,
                ty,
                span,
            } => {
                let kind_ok = if op.is_float() {
                    ty.is_float()
                } else {
                    ty.is_int() && !(*op == UnaryOp::SwapBytes && *ty == LirTy::Bit(8))
                };
                if !kind_ok {
                    self.error(format!("`{}` cannot take a `{ty}`", op.name()), *span);
                }
                self.check_operands_are(op.name(), &[src], ty, regs, *span);
                self.define_reg(regs, dst, ty, false, *span, func);
            }
            LirInst::MulAdd {
                a,
                b,
                c,
                dst,
                ty,
                span,
            } => {
                if !ty.is_float() {
                    self.error(
                        format!("`f.mul.add` needs a float type, found `{ty}`"),
                        *span,
                    );
                }
                self.check_operands_are("f.mul.add", &[a, b, c], ty, regs, *span);
                self.define_reg(regs, dst, ty, false, *span, func);
            }
            LirInst::Vector {
                op,
                args,
                dst,
                ty,
                span,
            } => {
                for reg in args.iter().filter(|reg| !regs.contains_key(reg.as_str())) {
                    self.error(format!("use of undefined register `{reg}`"), *span);
                }
                let types: Vec<&LirTy> = args
                    .iter()
                    .filter_map(|reg| regs.get(reg.as_str()).map(|def| def.ty))
                    .collect();
                if let Some(problem) = op.problem(&types, ty) {
                    self.error(problem, *span);
                }
                if dst.is_none() != (*op == VectorOp::Store) {
                    self.error("only a vector's store has no result".to_owned(), *span);
                }
                if let Some(dst) = dst {
                    self.define_reg(regs, dst, ty, false, *span, func);
                }
            }
            LirInst::CompileError { call_span, .. } => {
                lilac_error::bug!(*call_span, "`@compile_error` reached verify");
            }
            LirInst::Zero { place, span } => {
                if !places.contains_key(place.as_str()) {
                    self.error(
                        format!("zero of undeclared place `{place}` in `{}`", func.name),
                        *span,
                    );
                }
                assigned.insert(place.as_str());
            }
            LirInst::StoreField { .. }
            | LirInst::Store { .. }
            | LirInst::Convert { .. }
            | LirInst::FieldAddr { .. } => {
                self.verify_store_ops(func, inst, places, regs);
            }
            LirInst::AtomicLoad { .. }
            | LirInst::AtomicStore { .. }
            | LirInst::AtomicRmw { .. }
            | LirInst::CmpXchg { .. }
            | LirInst::Fence { .. } => self.verify_atomic(func, inst, regs),
            LirInst::ElemAddr {
                array,
                index,
                dst,
                ty,
                span,
            } => {
                self.verify_elem_addr(array, index, ty, *span, regs);
                self.check_type(ty, *span);
                self.define_reg(regs, dst, ty, false, *span, func);
            }
            LirInst::Format {
                template,
                holes,
                dst,
                span,
            } => {
                self.verify_format(template, holes, dst, *span, places, regs);
                assigned.insert(dst.as_str());
            }
        }
    }

    /// Checks `elem.addr`: `&array` is a `ref [N x T]`, `&index` a
    /// `#bit_native`, and the result `ref T`.
    fn verify_elem_addr(&mut self, array: &Reg, index: &Reg, ty: &LirTy, span: Span, regs: &Regs) {
        match regs.get(array.as_str()).map(|def| def.ty) {
            None => self.error(format!("use of undefined register `{array}`"), span),
            Some(LirTy::Ref(inner)) if matches!(**inner, LirTy::Array(..)) => {
                if let LirTy::Array(elem, _) = &**inner {
                    if !ty.is_ref() || **elem != *ty.strip_ref() {
                        self.error(
                            format!("`elem.addr` of `{inner}` must be `ref {elem}`, found `{ty}`"),
                            span,
                        );
                    }
                }
            }
            Some(found) => self.error(
                format!("`elem.addr` array `{array}` must be a `ref` array, found `{found}`"),
                span,
            ),
        }
        match regs.get(index.as_str()).map(|def| def.ty) {
            None => self.error(format!("use of undefined register `{index}`"), span),
            Some(LirTy::BitNative) => {}
            Some(found) => self.error(
                format!("`elem.addr` index `{index}` must be `#bit_native`, found `{found}`"),
                span,
            ),
        }
    }

    /// Verifies an atomic instruction: an integer type, a `ref` of that type
    /// as the address, operands of that type, and an ordering the
    /// instruction allows.
    fn verify_atomic<'a>(&mut self, func: &LirFunc, inst: &'a LirInst, regs: &mut Regs<'a>) {
        let (name, ptr, operands, dst, ty, order, span) = match inst {
            LirInst::AtomicLoad {
                ptr,
                dst,
                ty,
                order,
                span,
            } => ("atomic.load", ptr, Vec::new(), Some(dst), ty, *order, *span),
            LirInst::AtomicStore {
                value,
                ptr,
                ty,
                order,
                span,
            } => ("atomic.store", ptr, vec![value], None, ty, *order, *span),
            LirInst::AtomicRmw {
                ptr,
                value,
                dst,
                ty,
                order,
                span,
                ..
            } => ("atomic.rmw", ptr, vec![value], Some(dst), ty, *order, *span),
            LirInst::CmpXchg {
                ptr,
                expected,
                desired,
                dst,
                ty,
                order,
                span,
            } => (
                "atomic.cmpxchg",
                ptr,
                vec![expected, desired],
                Some(dst),
                ty,
                *order,
                *span,
            ),
            LirInst::Fence { order, span } => {
                if *order == AtomicOrdering::Relaxed {
                    self.error("`fence` cannot be `relaxed`".to_owned(), *span);
                }
                return;
            }
            _ => lilac_error::bug!(Span::dummy(), "non-atomic instruction in verify_atomic"),
        };
        let bad_order = match inst {
            LirInst::AtomicLoad { .. } => {
                matches!(order, AtomicOrdering::Release | AtomicOrdering::AcqRel)
            }
            LirInst::AtomicStore { .. } => {
                matches!(order, AtomicOrdering::Acquire | AtomicOrdering::AcqRel)
            }
            _ => false,
        };
        if bad_order {
            self.error(format!("`{name}` cannot be `{}`", order.name()), span);
        }
        if !ty.is_int() {
            self.error(
                format!("`{name}` needs a bit-container type, found `{ty}`"),
                span,
            );
        }
        match regs.get(ptr.as_str()).map(|def| def.ty) {
            None => self.error(format!("use of undefined register `{ptr}`"), span),
            Some(found) if !found.is_ref() || found.strip_ref() != ty => self.error(
                format!("`{name}` address `{ptr}` must be `ref {ty}`, found `{found}`"),
                span,
            ),
            Some(_) => {}
        }
        for reg in operands {
            match regs.get(reg.as_str()).map(|def| def.ty) {
                None => self.error(format!("use of undefined register `{reg}`"), span),
                Some(found) if found != ty => self.error(
                    format!("`{name}` operand `{reg}` must be `{ty}`, found `{found}`"),
                    span,
                ),
                Some(_) => {}
            }
        }
        if let Some(dst) = dst {
            self.define_reg(regs, dst, ty, false, span, func);
        }
    }

    /// Checks a place copy: the destination must be declared and the source
    /// operand's type must be compatible. Two reference places are compatible
    /// under opaque pointers (`ref X` -> `ref Y`), but a `ref`-to-value copy or
    /// two distinct value types are rejected, so an adapter such as a
    /// dereference cannot slip through as a raw pointer copy.
    fn check_copy_place(
        &mut self,
        src: &LirOperand,
        dst: &PlaceName,
        places: &Places,
        regs: &Regs,
        span: Span,
        func: &LirFunc,
    ) {
        let Some(dst_ty) = places.get(dst.as_str()).copied() else {
            self.error(
                format!("copy to undeclared place `{dst}` in `{}`", func.name),
                span,
            );
            return;
        };
        let src_ty = match src {
            LirOperand::Reg(reg) => regs.get(reg.as_str()).map(|def| def.ty),
            LirOperand::Place(place) => places.get(place.as_str()).copied(),
        };
        // Under opaque pointers any two reference places are layout-compatible,
        // so `ref X` -> `ref Y` is a pointer copy. A reference/value mix or two
        // distinct value types is still ill-typed.
        if let Some(src_ty) = src_ty.filter(|src_ty| {
            src_ty.is_ref() != dst_ty.is_ref() || (!src_ty.is_ref() && *src_ty != dst_ty)
        }) {
            self.error(
                format!(
                    "copy type mismatch in `{}`: `{src_ty}` -> `{dst_ty}`",
                    func.name
                ),
                span,
            );
        }
    }

    /// Checks `copy ref %src -> %dst`: both places are declared, `%src`
    /// holds a reference, and it points at `%dst`'s type (or at
    /// `#unknown`).
    fn check_copy_deref(
        &mut self,
        src: &PlaceName,
        dst: &PlaceName,
        places: &Places,
        span: Span,
        func: &LirFunc,
    ) {
        let src_ty = places.get(src.as_str()).copied();
        let dst_ty = places.get(dst.as_str()).copied();
        for (place, ty) in [(src, src_ty), (dst, dst_ty)] {
            if ty.is_none() {
                self.error(
                    format!("copy through undeclared place `{place}` in `{}`", func.name),
                    span,
                );
            }
        }
        let (Some(src_ty), Some(dst_ty)) = (src_ty, dst_ty) else {
            return;
        };
        let fits = match src_ty {
            LirTy::Ref(pointee) => **pointee == *dst_ty || pointee.name() == Some("unknown"),
            _ => false,
        };
        if !fits {
            self.error(
                format!(
                    "`copy ref {src}` in `{}` needs `ref {dst_ty}`, found `{src_ty}`",
                    func.name
                ),
                span,
            );
        }
    }

    /// Checks a `const` against its type: an integer must fit its bit
    /// container (or be the null reference), a float needs the float type of
    /// its width,
    /// and data must be declared and taken as a buffer or a byte address.
    fn check_const(&mut self, value: &LirConst, ty: &LirTy, span: Span) {
        let fits = match (value, ty) {
            (LirConst::Int(value), LirTy::Bit(bits)) => {
                *bits >= 64 || *value >> u32::from(*bits) == 0
            }
            // `#bit_native`'s width is the target's; lowering sizes it.
            (LirConst::Int(_), LirTy::BitNative) => true,
            (LirConst::Float(bits), LirTy::FBit(width)) => bits.width().bits() == u32::from(*width),
            (LirConst::Int(value), LirTy::Ref(_)) => *value == 0,
            (LirConst::Data(name), _) => {
                self.check_data_const(name, ty, span);
                true
            }
            _ => false,
        };
        if !fits {
            self.error(format!("`const {value}` cannot be a `{ty}`"), span);
        }
    }

    /// Checks a data `const`: declared data, taken as its address, a
    /// `ref #bit8`.
    fn check_data_const(&mut self, name: &Symbol, ty: &LirTy, span: Span) {
        if !self.module.data.iter().any(|datum| datum.name == *name) {
            self.error(
                format!("const of undeclared data `!{}`", name.as_str()),
                span,
            );
        }
        if *ty != LirTy::byte_ref() {
            self.error(
                format!("data-symbol const needs `ref #bit8`, found `{ty}`"),
                span,
            );
        }
    }

    /// Verifies stores and conversions (field stores, deref stores,
    /// width conversions, field addresses).
    fn verify_store_ops<'a>(
        &mut self,
        func: &LirFunc,
        inst: &'a LirInst,
        places: &Places,
        regs: &mut Regs<'a>,
    ) {
        match inst {
            LirInst::StoreField {
                value,
                obj,
                name,
                idx,
                span,
            } => {
                self.check_operand(value, regs, places, *span, func);
                self.check_field_ref(obj, name, *idx, *span, places);
            }
            LirInst::Store { src, dst, span } => {
                self.check_operand(src, regs, places, *span, func);
                match places.get(dst.as_str()).copied() {
                    Some(ty) if ty.is_ref() => {}
                    _ => {
                        self.error(format!("store through non-reference place `{dst}`"), *span);
                    }
                }
            }
            LirInst::Convert {
                op,
                src,
                dst,
                ty,
                span,
            } => {
                match regs.get(src.as_str()) {
                    None => self.error(format!("use of undefined register `{src}`"), *span),
                    Some(def) => {
                        // The number conversions; `bitcast` and the width
                        // changes are the backend's to check.
                        let (from_float, to_float) = match op {
                            ConvertOp::IntToFloat | ConvertOp::UintToFloat => (false, true),
                            ConvertOp::FloatToInt | ConvertOp::FloatToUint => (true, false),
                            ConvertOp::FloatConvert => (true, true),
                            _ => {
                                self.check_type(ty, *span);
                                self.define_reg(regs, dst, ty, false, *span, func);
                                return;
                            }
                        };
                        let kind = |float: bool, ty: &LirTy| {
                            if float {
                                ty.is_float()
                            } else {
                                ty.is_int()
                            }
                        };
                        if !kind(from_float, def.ty) || !kind(to_float, ty) {
                            self.error(
                                format!("`{}` cannot convert `{}` to `{ty}`", op.name(), def.ty),
                                *span,
                            );
                        }
                    }
                }
                self.check_type(ty, *span);
                self.define_reg(regs, dst, ty, false, *span, func);
            }
            LirInst::FieldAddr {
                obj,
                name,
                idx,
                dst,
                ty,
                span,
            } => {
                self.check_field_ref(obj, name, *idx, *span, places);
                self.check_type(ty, *span);
                self.define_reg(regs, dst, ty, false, *span, func);
            }
            _ => {
                lilac_error::bug!(Span::dummy(), "non-store instruction in store verifier");
            }
        }
    }

    /// Tracks call places (declared) and marks outputs assigned.
    fn track_call_places<'a>(
        &mut self,
        places: &Places,
        assigned: &mut HashSet<&'a str>,
        ins: &'a [PlaceName],
        outs: &'a [PlaceName],
        span: Span,
    ) {
        for place in ins.iter().chain(outs.iter()) {
            if !places.contains_key(place.as_str()) {
                self.error(format!("call through undeclared place `{place}`"), span);
            }
        }
        for place in outs {
            assigned.insert(place.as_str());
        }
    }

    /// Checks a field reference against its owner's layout (name and index).
    fn check_field_ref(
        &mut self,
        obj: &PlaceName,
        name: &str,
        idx: u32,
        span: Span,
        places: &Places,
    ) {
        let Some(owner_ty) = places.get(obj.as_str()).copied() else {
            self.error(format!("field of undeclared place `{obj}`"), span);
            return;
        };
        let owner_ty = owner_ty.strip_ref();
        let Some(layout) = fields_of(&self.module.layouts, owner_ty) else {
            self.error(
                format!("field of `{obj}` with unknown layout `{owner_ty}`"),
                span,
            );
            return;
        };
        let Some((field_name, _)) = layout.get(idx as usize) else {
            self.error(
                format!("field index `{idx}` out of bounds for `{owner_ty}`"),
                span,
            );
            return;
        };
        if field_name != name {
            self.error(
                format!("field `.{name}` is not at index `{idx}` of `{owner_ty}`"),
                span,
            );
        }
    }

    /// Checks `addr.func` (target exists, type known).
    fn check_addr_func(&mut self, target: &Symbol, ty: &LirTy, span: Span) {
        if !self.module.funcs.iter().any(|item| item.name == *target) {
            self.error(format!("address of unknown function `{target}`"), span);
        }
        self.check_type(ty, span);
    }

    /// Checks `addr.global`: the global is declared and the result is a
    /// reference to its type (opaque for a `ref` global).
    fn check_addr_global(&mut self, global: &Symbol, ty: &LirTy, span: Span) {
        let Some(declared) = self.module.globals.iter().find(|item| item.name == *global) else {
            self.error(
                format!("address of unknown global `!{}`", global.as_str()),
                span,
            );
            return;
        };
        let fits = *ty == declared.ty.clone().to_ref()
            || (matches!(declared.ty, LirTy::Ref(_)) && *ty == LirTy::opaque_ref());
        if !fits {
            self.error(
                format!(
                    "`addr.global !{}` needs `ref {}`, found `{ty}`",
                    global.as_str(),
                    declared.ty
                ),
                span,
            );
        }
        self.check_type(ty, span);
    }

    /// Checks `load`/`addr` (place exists, type known) and defines the reg.
    fn verify_mem_op<'a>(
        &mut self,
        func: &LirFunc,
        inst: &'a LirInst,
        places: &Places,
        regs: &mut Regs<'a>,
    ) {
        let (place, dst, ty, span) = match inst {
            LirInst::Load { src, dst, ty, span } => (src, dst, ty, span),
            LirInst::Addr {
                place,
                dst,
                ty,
                span,
            } => (place, dst, ty, span),
            _ => lilac_error::bug!(Span::dummy(), "non-memory instruction in verify_mem_op"),
        };
        if !places.contains_key(place.as_str()) {
            self.error(
                format!("address of undeclared place `{place}` in `{}`", func.name),
                *span,
            );
        }
        self.check_type(ty, *span);
        self.define_reg(regs, dst, ty, false, *span, func);
    }

    /// An indirect C call: a defined register, C-typed places, at most one
    /// out.
    fn check_c_call(
        &mut self,
        reg: &Reg,
        ins: &[PlaceName],
        outs: &[PlaceName],
        places: &Places,
        span: Span,
        regs: &Regs,
    ) {
        if !regs.contains_key(reg.as_str()) {
            self.error(format!("call through undefined register `{reg}`"), span);
        }
        if outs.len() > 1 {
            self.error(
                format!("C call through `{reg}` has {} outs", outs.len()),
                span,
            );
        }
        for place in ins.iter().chain(outs) {
            if places
                .get(place.as_str())
                .is_some_and(|ty| !is_c_abi_type(ty))
            {
                self.error(
                    format!("C call through `{reg}` passes the non-C place `{place}`"),
                    span,
                );
            }
        }
    }

    /// Checks a call target: register definedness for indirect calls,
    /// name and arity for direct calls, signature for builtin calls.
    fn check_call_target(
        &mut self,
        callee: &LirCallee,
        ins: &[PlaceName],
        outs: &[PlaceName],
        places: &Places,
        span: Span,
        regs: &Regs,
    ) {
        match callee {
            LirCallee::Reg(reg) => {
                if !regs.contains_key(reg.as_str()) {
                    self.error(format!("call through undefined register `{reg}`"), span);
                }
            }
            LirCallee::CReg(reg) => self.check_c_call(reg, ins, outs, places, span, regs),
            LirCallee::Func(target) => {
                let Some(found) = self.module.funcs.iter().find(|func| func.name == *target) else {
                    self.error(format!("call to unknown function `{target}`"), span);
                    return;
                };
                let ins_fit = if found.variadic {
                    ins.len() >= found.ins.len()
                } else {
                    ins.len() == found.ins.len()
                };
                if !ins_fit || outs.len() != found.outs.len() {
                    let at_least = if found.variadic { "at least " } else { "" };
                    self.error(
                        format!(
                            "call to `{target}` takes {at_least}{} in and {} out, found {} in and {} out",
                            found.ins.len(),
                            found.outs.len(),
                            ins.len(),
                            outs.len(),
                        ),
                        span,
                    );
                    return;
                }
                for place in &ins[found.ins.len()..] {
                    if let Some(ty) = places.get(place.as_str()) {
                        if !is_variadic_arg_type(ty) {
                            self.error(
                                format!("variadic argument `{place}` to `{target}` has type `{ty}`, which C would promote"),
                                span,
                            );
                        }
                    }
                }
            }
            LirCallee::Builtin(name) => {
                let sig = name.sig();
                if ins.len() != sig.ins.len() || outs.len() != sig.outs.len() {
                    self.error(
                        format!(
                            "call to `{name}` takes {} in and {} out, found {} in and {} out",
                            sig.ins.len(),
                            sig.outs.len(),
                            ins.len(),
                            outs.len(),
                        ),
                        span,
                    );
                    return;
                }
                let slots = ins
                    .iter()
                    .zip(&sig.ins)
                    .map(|slot| ("input", slot))
                    .chain(outs.iter().zip(&sig.outs).map(|slot| ("output", slot)));
                for (side, (place, expected)) in slots {
                    match places.get(place.as_str()) {
                        // Under opaque pointers any reference fits a
                        // reference slot, as in a place copy.
                        Some(actual)
                            if *actual == expected || (actual.is_ref() && expected.is_ref()) => {}
                        actual => {
                            let actual =
                                actual.map_or("undeclared".to_owned(), ToString::to_string);
                            self.error(
                                format!(
                                    "builtin `{name}` {side} `{place}` is `{actual}`, expected `{expected}`"
                                ),
                                span,
                            );
                        }
                    }
                }
            }
        }
    }

    /// Checks a `field` against its owner's layout (name, index, and type).
    fn check_field_layout(
        &mut self,
        owner_ty: &LirTy,
        name: &str,
        idx: u32,
        ty: &LirTy,
        span: Span,
    ) {
        let owner_ty = owner_ty.strip_ref();
        let Some(layout) = fields_of(&self.module.layouts, owner_ty) else {
            self.error(format!("field with unknown layout `{owner_ty}`"), span);
            return;
        };
        let Some((field_name, field_ty)) = layout.get(idx as usize) else {
            self.error(
                format!("field index `{idx}` out of bounds for `{owner_ty}`"),
                span,
            );
            return;
        };
        if field_name != name || field_ty != ty {
            self.error(
                format!("field `.{name}` is `{field_ty}` at index `{idx}`, not `{ty}`"),
                span,
            );
        }
    }

    /// Checks arithmetic widths. Integer ops need bit-container operands and
    /// result; float ops need `#fbit16/32/64/128` operands (real float
    /// containers), with a `#bit8` result for float comparisons.
    fn check_arith_width(
        &mut self,
        op: &ArithOp,
        ty: &LirTy,
        lhs: &Reg,
        rhs: &Reg,
        regs: &Regs,
        span: Span,
    ) {
        let is_float_arith = op.is_float_arith();
        let is_float_cmp = op.is_float() && op.is_comparison();
        if is_float_cmp {
            if *ty != LirTy::Bit(8) {
                self.error(
                    format!("`{}` needs a `#bit8` result, found `{ty}`", print_op(op)),
                    span,
                );
            }
        } else if is_float_arith {
            if !ty.is_float() {
                self.error(
                    format!("`{}` needs a float type, found `{ty}`", print_op(op)),
                    span,
                );
                return;
            }
        } else if !ty.is_int() {
            self.error(
                format!(
                    "`{}` needs a bit-container type, found `{ty}`",
                    print_op(op)
                ),
                span,
            );
            return;
        }
        if !(is_float_arith || is_float_cmp) {
            // Integer operands must match each other, and the result unless
            // the op is a comparison (whose result is `#bit8`).
            let operand_tys: Vec<&LirTy> = [lhs, rhs]
                .iter()
                .filter_map(|reg| regs.get(reg.as_str()).map(|def| def.ty))
                .collect();
            if let [left, right] = operand_tys.as_slice() {
                let is_eq = matches!(op, ArithOp::Eq);
                let mismatched = left != right
                    || (!is_eq && !left.is_int())
                    || (!op.is_comparison() && *left != ty)
                    || (op.is_comparison() && *ty != LirTy::Bit(8));
                if mismatched {
                    self.error(
                        format!(
                            "`{}` operands `{left}`/`{right}` do not match result `{ty}`",
                            print_op(op)
                        ),
                        span,
                    );
                }
            }
            return;
        }
        for reg in [lhs, rhs] {
            if let Some(def) = regs.get(reg.as_str()) {
                if !def.ty.is_float() {
                    self.error(
                        format!(
                            "`{}` needs float operands, found `{}` in `{reg}`",
                            print_op(op),
                            def.ty
                        ),
                        span,
                    );
                }
            }
        }
    }

    fn check_operand(
        &mut self,
        operand: &LirOperand,
        regs: &Regs,
        places: &Places,
        span: Span,
        func: &LirFunc,
    ) {
        match operand {
            LirOperand::Reg(reg) => {
                if !regs.contains_key(reg.as_str()) {
                    self.error(
                        format!("use of undefined register `{reg}` in `{}`", func.name),
                        span,
                    );
                }
            }
            LirOperand::Place(place) => {
                if !places.contains_key(place.as_str()) {
                    self.error(
                        format!("use of undeclared place `{place}` in `{}`", func.name),
                        span,
                    );
                }
            }
        }
    }

    /// Checks that each operand register is defined with type `ty`.
    fn check_operands_are(
        &mut self,
        what: &str,
        operands: &[&Reg],
        ty: &LirTy,
        regs: &Regs,
        span: Span,
    ) {
        for reg in operands {
            match regs.get(reg.as_str()) {
                None => self.error(format!("use of undefined register `{reg}`"), span),
                Some(def) if def.ty != ty => self.error(
                    format!("`{what}` operand `{reg}` is a `{}`, not a `{ty}`", def.ty),
                    span,
                ),
                Some(_) => {}
            }
        }
    }

    fn check_type(&mut self, ty: &LirTy, span: Span) {
        if !self.valid_type(ty) {
            self.error(format!("unknown type `{ty}`"), span);
        }
    }

    fn define_reg<'a>(
        &mut self,
        regs: &mut Regs<'a>,
        dst: &'a Reg,
        ty: &'a LirTy,
        is_const: bool,
        span: Span,
        func: &LirFunc,
    ) {
        // A register holds a scalar; an aggregate lives in a place, and is
        // copied, zeroed and compared there (an unknown type is reported
        // as one already).
        if !ty.is_scalar() && self.valid_type(ty) {
            self.error(
                format!(
                    "register `{dst}` in `{}` holds the aggregate `{ty}`; aggregates live in places",
                    func.name
                ),
                span,
            );
        }
        if regs.insert(dst.as_str(), RegDef { is_const, ty }).is_some() {
            self.error(
                format!("register `{dst}` defined twice in `{}`", func.name),
                span,
            );
        }
    }

    fn verify_term(&mut self, func: &LirFunc, term: &LirTerm, regs: &Regs, has_fallthrough: bool) {
        let labels: HashSet<&str> = func
            .blocks
            .iter()
            .map(|block| block.label.as_str())
            .collect();
        match term {
            LirTerm::Branch { target, span } => {
                if !labels.contains(target.as_str()) {
                    self.error(
                        format!("branch to unknown block `{target}` in `{}`", func.name),
                        *span,
                    );
                }
            }
            LirTerm::BranchIf {
                cond,
                then,
                els,
                span,
            } => {
                match regs.get(cond.as_str()) {
                    None => {
                        self.error(format!("branch on undefined register `{cond}`"), *span);
                    }
                    Some(def) if def.is_const => {
                        self.error(
                            format!(
                                "branch on constant `{cond}`; lowering decides constant conditions"
                            ),
                            *span,
                        );
                    }
                    Some(_) => {}
                }
                for target in [then].into_iter().chain(els.as_ref()) {
                    if !labels.contains(target.as_str()) {
                        self.error(
                            format!("branch to unknown block `{target}` in `{}`", func.name),
                            *span,
                        );
                    }
                }
                if els.is_none() && !has_fallthrough {
                    self.error(
                        format!(
                            "`branch.if` without an `else` in `{}` has no following block for its false edge",
                            func.name
                        ),
                        *span,
                    );
                }
            }
            LirTerm::Return { .. } | LirTerm::Unreachable { .. } => {}
        }
    }
}

/// `size S align A, offsets [..]`, for a layout mismatch.
fn describe_layout(layout: &LirLayout) -> String {
    let offsets: Vec<String> = layout
        .fields
        .iter()
        .map(|field| field.offset.to_string())
        .collect();
    format!(
        "size {} align {}, offsets [{}]",
        layout.size,
        layout.align,
        offsets.join(", ")
    )
}
