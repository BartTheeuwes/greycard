//! A check, without Windows, for what FXC will not compile.
//!
//! On DX12 wgpu compiles the HLSL naga writes with DXC where it loads
//! `dxcompiler.dll`, and with FXC, the old compiler Windows carries,
//! where it does not, on any DX12 device. FXC keeps a function's local
//! arrays in indexable registers, so `a[i] = v` on an array variable of
//! its own compiles; but an array reached through a struct's member or
//! through another array, and a vector's component or a matrix's
//! column, are laid out in plain registers, which it cannot index. It
//! writes one by unrolling the loop around it until the index is a
//! constant: a warning (X3550) where it can, and where it cannot (the
//! index no loop's counter, or the loop not one it unrolls) an error
//! (X3500, X3511) and no pipeline (issue 600: the viewport's gamut op).
//!
//! Unrolling the loop around such a write unrolls every loop around
//! that one too, and FXC inlines every function, so a loop around a
//! call reaches the writes in the function called. A loop to a bound
//! it cannot count it unrolls until the code is too large, and gives
//! up: X3511, "unable to unroll loop ... (46 iterations)" (issue 600's
//! second round: Lens blur's `pp_frame`, whose 2x2 loops to
//! `min(y0 + 2, h)` call a premultiply that writes components, and
//! Markesteijn's `output`, whose loop to `ndir` holds one).
//!
//! We hold every shader to having no nested write of the kind, in or
//! out of a loop, and no component write but inside loops that all
//! count from a constant to a constant, those around the calls that
//! reach it included, and by an index made of their counters and
//! constants alone: unrolling makes no other index a constant. The
//! variable is a function's, a private one, or one a pointer argument
//! points to.
//!
//! FXC also drops a loop it reckons runs no times, with a warning
//! (X3557) and no error, so the pipeline is made and the shader runs
//! as if the loop were not there. It so reckons an unsigned loop from
//! `y - 1u` to `y + 1u`, to `y`, and from `y + 1u` down to `y - 2u`,
//! where `y` is an argument's member or a uniform (#808: Markesteijn's
//! `homogeneity` and `output` around a site). From `y` to `y + 2u`,
//! over `i32`, to a bound of another value, or to `!=` a bound, it
//! counts right. We hold every shader to having no unsigned loop whose
//! start and bound are one value with a constant added or subtracted,
//! a subtraction in at least one ([`dropped_loops`]), though FXC was
//! seen to count one from `y * 2u - 1u` to `y * 2u + 1u` right; such a
//! loop counts from zero instead, and the index carries the offset.

use wgpu::naga;

/// A write through a non-constant index into a variable's array,
/// vector, or matrix.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Write {
    /// The function it is in.
    pub function: String,
    /// Its line in the WGSL, from one.
    pub line: u32,
    /// The array is reached through a member or another array: FXC
    /// cannot index it (see the module's text).
    pub nested: bool,
    /// It writes a vector's component or a matrix's column: FXC writes
    /// one only by unrolling a counted loop around it.
    pub component: bool,
    /// Where it is a component write, its index is made only of
    /// constants and the counters of the counted loops around it, so
    /// unrolling them makes it a constant. True of any other write.
    pub by_counter: bool,
    /// It is inside a loop.
    pub in_loop: bool,
    /// The innermost loop around it counts from a constant to a
    /// constant (a `for` whose start and bound are literals or
    /// constants), so FXC can unroll it.
    pub constant_bound: bool,
    /// Every loop around it so counts, so FXC can unroll them all.
    pub every_bound: bool,
    /// Where this is a call, not the write: the function called, which
    /// writes components (or calls one that does) and so is unrolled
    /// with the loops around the call. Its line is the call's.
    pub through: Option<String>,
}

/// Every write through a non-constant index into an array, a vector,
/// or a matrix in a function's or a private variable, in `source`,
/// which must parse; and every call in a loop to a function that
/// writes a component or calls one that does ([`Write::through`]).
pub fn dynamic_array_writes(source: &str) -> Vec<Write> {
    let (module, Found { mut out, calls, .. }) = walk(source);
    // The functions FXC unrolls around: those with a component write,
    // and those that call one, to a fixed point.
    let name =
        |h: naga::Handle<naga::Function>| module.functions[h].name.clone().unwrap_or_default();
    let mut unrolled: Vec<_> = module
        .functions
        .iter()
        .filter(|(_, f)| {
            out.iter()
                .any(|w| w.component && f.name.as_ref() == Some(&w.function))
        })
        .map(|(h, _)| h)
        .collect();
    loop {
        let more: Vec<_> = calls
            .iter()
            .filter(|c| unrolled.contains(&c.callee))
            .filter_map(|c| c.caller)
            .filter(|h| !unrolled.contains(h))
            .collect();
        if more.is_empty() {
            break;
        }
        unrolled.extend(more);
    }
    for call in calls {
        if unrolled.contains(&call.callee) && !call.loops.is_empty() {
            out.push(Write {
                function: call.function,
                line: call.line,
                nested: false,
                component: false,
                by_counter: true,
                in_loop: true,
                constant_bound: call.loops.last().copied().unwrap_or(false),
                every_bound: call.loops.iter().all(|&b| b),
                through: Some(name(call.callee)),
            });
        }
    }
    out
}

/// The writes in `source` FXC cannot compile: every
/// [`Write::nested`], a [`Write::component`] or a call
/// [`Write::through`] one not inside loops that are all
/// [`Write::every_bound`], and a component write not
/// [`Write::by_counter`].
pub fn unaddressable_writes(source: &str) -> Vec<Write> {
    dynamic_array_writes(source)
        .into_iter()
        .filter(|w| {
            w.nested
                || !w.by_counter
                || ((w.component || w.through.is_some()) && !(w.in_loop && w.every_bound))
        })
        .collect()
}

/// A loop FXC drops as one of no iterations (X3557).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DroppedLoop {
    /// The function it is in.
    pub function: String,
    /// Its line in the WGSL, from one.
    pub line: u32,
}

/// Every loop in `source`, which must parse, of the shape FXC drops:
/// an unsigned counter whose start and bound are one value with a
/// constant added or subtracted, a subtraction in at least one (see
/// the module's text).
pub fn dropped_loops(source: &str) -> Vec<DroppedLoop> {
    walk(source).1.dropped
}

/// What a walk over every function finds.
#[derive(Default)]
struct Found {
    out: Vec<Write>,
    calls: Vec<Call>,
    dropped: Vec<DroppedLoop>,
}

/// Parses `source`, which must parse, and walks every function and
/// entry point in it.
fn walk(source: &str) -> (naga::Module, Found) {
    let module = naga::front::wgsl::parse_str(source)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
    let functions: Vec<(Option<naga::Handle<naga::Function>>, &naga::Function)> = module
        .functions
        .iter()
        .map(|(h, f)| (Some(h), f))
        .chain(module.entry_points.iter().map(|e| (None, &e.function)))
        .collect();
    let mut found = Found::default();
    for &(handle, function) in &functions {
        let mut walk = Walk {
            module: &module,
            function,
            handle,
            source,
            loops: Vec::new(),
            found: &mut found,
        };
        walk.block(&function.body);
    }
    (module, found)
}

/// A call, as found.
struct Call {
    /// The calling function's name, and its handle (none for an entry
    /// point).
    function: String,
    caller: Option<naga::Handle<naga::Function>>,
    callee: naga::Handle<naga::Function>,
    line: u32,
    /// For each loop around the call, whether it has a constant bound.
    loops: Vec<bool>,
}

/// What a store's pointer indexes by a non-constant index.
struct Index {
    /// [`Write::nested`].
    nested: bool,
    /// [`Write::component`].
    component: bool,
    /// [`Write::by_counter`].
    by_counter: bool,
}

struct Walk<'a> {
    module: &'a naga::Module,
    function: &'a naga::Function,
    handle: Option<naga::Handle<naga::Function>>,
    source: &'a str,
    /// For each loop around the statement, its counter where it has a
    /// constant bound.
    loops: Vec<Option<naga::Handle<naga::LocalVariable>>>,
    found: &'a mut Found,
}

impl Walk<'_> {
    fn block(&mut self, block: &naga::Block) {
        use naga::Statement as S;
        // The locals this block has set to a constant so far: a loop's
        // counter declared inside another loop starts by a store, not
        // by its variable's initializer.
        let mut set = Vec::new();
        // The value each local was last stored in this block.
        let mut stored = Vec::new();
        for (statement, span) in block.span_iter() {
            match statement {
                S::Block(b) => self.block(b),
                S::If { accept, reject, .. } => {
                    self.block(accept);
                    self.block(reject);
                }
                S::Switch { cases, .. } => {
                    for case in cases {
                        self.block(&case.body);
                    }
                }
                S::Loop {
                    body, continuing, ..
                } => {
                    if self.dropped(body, &stored) {
                        self.found.dropped.push(DroppedLoop {
                            function: self.function.name.clone().unwrap_or_default(),
                            line: span.location(self.source).line_number,
                        });
                    }
                    self.loops.push(self.constant_bound(body, &set));
                    self.block(body);
                    self.block(continuing);
                    self.loops.pop();
                }
                S::Store { pointer, value } => {
                    if let naga::Expression::LocalVariable(v) = self.function.expressions[*pointer]
                    {
                        stored.push((v, *value));
                        if self.is_constant(*value) {
                            set.push(v);
                        }
                    }
                    if let Some(Index {
                        nested,
                        component,
                        by_counter,
                    }) = self.dynamic_index(*pointer)
                    {
                        self.found.out.push(Write {
                            function: self.function.name.clone().unwrap_or_default(),
                            line: span.location(self.source).line_number,
                            nested,
                            component,
                            by_counter,
                            in_loop: !self.loops.is_empty(),
                            constant_bound: self.loops.last().is_some_and(Option::is_some),
                            every_bound: self.loops.iter().all(Option::is_some),
                            through: None,
                        });
                    }
                }
                S::Call { function, .. } => self.found.calls.push(Call {
                    function: self.function.name.clone().unwrap_or_default(),
                    caller: self.handle,
                    callee: *function,
                    line: span.location(self.source).line_number,
                    loops: self.loops.iter().map(Option::is_some).collect(),
                }),
                _ => {}
            }
        }
    }

    /// What `pointer` indexes in a function's, a private, or a pointer
    /// argument's variable by a non-constant index. None where nothing.
    fn dynamic_index(&self, pointer: naga::Handle<naga::Expression>) -> Option<Index> {
        use naga::Expression as E;
        let pointee = |ty: naga::Handle<naga::Type>| match self.module.types[ty].inner {
            naga::TypeInner::Pointer {
                base,
                space: naga::AddressSpace::Function | naga::AddressSpace::Private,
            } => Some(base),
            _ => None,
        };
        // The chain from the variable down to the pointer: each step's
        // index, an expression where it is not a constant.
        let mut chain = Vec::new();
        let mut at = pointer;
        let root_ty = loop {
            match self.function.expressions[at] {
                E::Access { base, index } => {
                    chain.push(Err(index));
                    at = base;
                }
                E::AccessIndex { base, index } => {
                    chain.push(Ok(index));
                    at = base;
                }
                E::LocalVariable(v) => break self.function.local_variables[v].ty,
                E::GlobalVariable(g) => {
                    let global = &self.module.global_variables[g];
                    if global.space != naga::AddressSpace::Private {
                        return None;
                    }
                    break global.ty;
                }
                E::FunctionArgument(a) => {
                    break pointee(self.function.arguments[a as usize].ty)?;
                }
                _ => return None,
            }
        };
        // Down the types, step by step, from the variable; past a
        // matrix's column, its vector.
        let types = &self.module.types;
        let mut ty = Some(&types[root_ty].inner);
        let (mut nested, mut component, mut found) = (false, false, false);
        let mut by_counter = true;
        for (depth, step) in chain.into_iter().rev().enumerate() {
            use naga::TypeInner as T;
            let dynamic = step.is_err_and(|i| !self.is_constant(i));
            ty = match (ty, step) {
                (Some(T::Array { base, .. }), _) => {
                    if dynamic {
                        found = true;
                        nested |= depth > 0;
                    }
                    Some(&types[*base].inner)
                }
                (Some(T::Struct { members, .. }), Ok(member)) => {
                    Some(&types[members[member as usize].ty].inner)
                }
                // A matrix's column, then a vector's component: the
                // vector needs no type of its own here.
                (Some(T::Matrix { .. }) | Some(T::Vector { .. }) | None, _) => {
                    if dynamic {
                        found = true;
                        component = true;
                        by_counter &= step.is_err_and(|i| self.of_counters(i));
                    }
                    None
                }
                _ => break,
            };
        }
        found.then_some(Index {
            nested,
            component,
            by_counter,
        })
    }

    /// Whether `e` is made only of constants and the counters of the
    /// counted loops around the statement: `k`, `k + 1`, `u32(3 - k)`.
    fn of_counters(&self, e: naga::Handle<naga::Expression>) -> bool {
        use naga::Expression as E;
        match self.function.expressions[e] {
            E::Load { pointer } => match self.function.expressions[pointer] {
                E::LocalVariable(v) => self.loops.contains(&Some(v)),
                _ => false,
            },
            E::Unary { expr, .. } | E::As { expr, .. } => self.of_counters(expr),
            E::Binary { left, right, .. } => self.of_counters(left) && self.of_counters(right),
            _ => self.is_constant(e),
        }
    }

    /// Whether `e` is a constant: a literal, a named constant, or a
    /// zero value.
    fn is_constant(&self, e: naga::Handle<naga::Expression>) -> bool {
        matches!(
            self.function.expressions[e],
            naga::Expression::Literal(_)
                | naga::Expression::Constant(_)
                | naga::Expression::ZeroValue(_)
        )
    }

    /// The counter of a loop with `body` that counts from a constant to
    /// a constant, None where it does not: its first test
    /// (`if cond {} else { break }`, as naga lowers a `for`) compares a
    /// variable whose start is a constant with a constant, its start the
    /// variable's initializer or a store in `set` (the locals set to a
    /// constant before the loop).
    fn constant_bound(
        &self,
        body: &naga::Block,
        set: &[naga::Handle<naga::LocalVariable>],
    ) -> Option<naga::Handle<naga::LocalVariable>> {
        use naga::Expression as E;
        let condition = break_test(body)?;
        let E::Binary { left, right, .. } = self.function.expressions[condition] else {
            return None;
        };
        let counter = |e: naga::Handle<naga::Expression>| match self.function.expressions[e] {
            E::Load { pointer } => match self.function.expressions[pointer] {
                E::LocalVariable(v) => (set.contains(&v)
                    || self.function.local_variables[v]
                        .init
                        .is_some_and(|i| self.is_constant(i)))
                .then_some(v),
                _ => None,
            },
            _ => None,
        };
        if self.is_constant(right) {
            counter(left)
        } else if self.is_constant(left) {
            counter(right)
        } else {
            None
        }
    }

    /// Whether FXC drops a loop with `body` as one of no iterations
    /// (X3557): its first test orders a `u32` counter against a bound,
    /// and the counter's start, the last value `stored` in it before
    /// the loop, and the bound are one expression with a constant added
    /// or subtracted, a subtraction in at least one of them.
    fn dropped(
        &self,
        body: &naga::Block,
        stored: &[(
            naga::Handle<naga::LocalVariable>,
            naga::Handle<naga::Expression>,
        )],
    ) -> bool {
        use naga::BinaryOperator as B;
        use naga::Expression as E;
        let expressions = &self.function.expressions;
        let Some(condition) = break_test(body) else {
            return false;
        };
        let E::Binary { op, left, right } = expressions[condition] else {
            return false;
        };
        if !matches!(op, B::Less | B::LessEqual | B::Greater | B::GreaterEqual) {
            return false;
        }
        let counter = |e: naga::Handle<naga::Expression>| match expressions[e] {
            E::Load { pointer } => match expressions[pointer] {
                E::LocalVariable(v) => Some(v),
                _ => None,
            },
            _ => None,
        };
        let (v, bound) = match (counter(left), counter(right)) {
            (Some(v), _) => (v, right),
            (_, Some(v)) => (v, left),
            _ => return false,
        };
        if !matches!(
            self.module.types[self.function.local_variables[v].ty].inner,
            naga::TypeInner::Scalar(naga::Scalar {
                kind: naga::ScalarKind::Uint,
                ..
            })
        ) {
            return false;
        }
        let Some(start) = stored.iter().rev().find(|(s, _)| *s == v).map(|&(_, e)| e) else {
            return false;
        };
        let (Some((from, less)), Some((to, under))) = (self.offset(start), self.offset(bound))
        else {
            return false;
        };
        (less || under) && self.same(from, to)
    }

    /// `e` as a base that is no constant and a constant added to it or
    /// subtracted from it: the base, and whether it is subtracted.
    /// None where `e` is a constant.
    fn offset(
        &self,
        e: naga::Handle<naga::Expression>,
    ) -> Option<(naga::Handle<naga::Expression>, bool)> {
        use naga::BinaryOperator as B;
        use naga::Expression as E;
        let (base, less) = match self.function.expressions[e] {
            E::Binary {
                op: B::Add,
                left,
                right,
            } if self.is_constant(right) => (left, false),
            E::Binary {
                op: B::Add,
                left,
                right,
            } if self.is_constant(left) => (right, false),
            E::Binary {
                op: B::Subtract,
                left,
                right,
            } if self.is_constant(right) => (left, true),
            _ => (e, false),
        };
        (!self.is_constant(base)).then_some((base, less))
    }

    /// Whether `a` and `b` are the same expression, written twice or
    /// once: `id.y` in a loop's start and in its bound.
    fn same(&self, a: naga::Handle<naga::Expression>, b: naga::Handle<naga::Expression>) -> bool {
        use naga::Expression as E;
        a == b
            || match (&self.function.expressions[a], &self.function.expressions[b]) {
                (E::AccessIndex { base: x, index: i }, E::AccessIndex { base: y, index: j }) => {
                    i == j && self.same(*x, *y)
                }
                (E::Access { base: x, index: i }, E::Access { base: y, index: j }) => {
                    self.same(*x, *y) && self.same(*i, *j)
                }
                (E::Load { pointer: p }, E::Load { pointer: q }) => self.same(*p, *q),
                (
                    E::Binary {
                        op: o,
                        left: l,
                        right: r,
                    },
                    E::Binary {
                        op: p,
                        left: m,
                        right: s,
                    },
                ) => o == p && self.same(*l, *m) && self.same(*r, *s),
                (
                    E::As {
                        expr: x,
                        kind: k,
                        convert: c,
                    },
                    E::As {
                        expr: y,
                        kind: l,
                        convert: d,
                    },
                ) => k == l && c == d && self.same(*x, *y),
                (E::Literal(x), E::Literal(y)) => x == y,
                (E::Constant(x), E::Constant(y)) => x == y,
                (E::FunctionArgument(x), E::FunctionArgument(y)) => x == y,
                (E::GlobalVariable(x), E::GlobalVariable(y)) => x == y,
                (E::LocalVariable(x), E::LocalVariable(y)) => x == y,
                _ => false,
            }
    }
}

/// A loop's first test, `if cond {} else { break }`, as naga lowers a
/// `for`: its condition.
fn break_test(body: &naga::Block) -> Option<naga::Handle<naga::Expression>> {
    use naga::Statement as S;
    body.iter().find_map(|s| match s {
        S::If {
            condition,
            accept,
            reject,
        } if accept.is_empty() && matches!(reject.first(), Some(S::Break)) => Some(*condition),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHADER: &str = "
struct Pair { a: array<f32, 4>, n: i32 };
var<private> kept: array<f32, 4>;
@group(0) @binding(0) var<storage, read_write> out: array<f32>;
@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    var own: array<f32, 4>;
    var pair: Pair;
    var rows: array<array<f32, 2>, 2>;
    let n = i32(id.x);
    own[n] = 1.0;
    pair.a[2] = 1.0;
    pair.a[pair.n] = 1.0;
    for (var i = 0; i < 4; i++) {
        pair.a[i] = 2.0;
    }
    for (var i = 0; i < n; i++) {
        rows[0][i] = 3.0;
        kept[i] = 1.0;
        for (var j = 0; j < 2; j++) {
            pair.a[j] = 4.0;
        }
    }
    out[n] = own[0] + pair.a[0] + rows[0][0] + kept[0];
}
";

    #[test]
    fn writes_are_found_and_told_apart() {
        let found = dynamic_array_writes(SHADER);
        let at = |line| found.iter().find(|w| w.line == line).cloned();
        // A variable's own array, outside a loop: addressable.
        let own = at(11).expect("own[n]");
        assert!(!own.nested && !own.in_loop, "{own:?}");
        // A constant index is no dynamic write.
        assert!(at(12).is_none(), "{found:?}");
        // A member's array by a non-loop index: FXC's X3500.
        assert!(at(13).expect("pair.a[pair.n]").nested);
        // In a counted loop, FXC unrolls it.
        let counted = at(15).expect("pair.a[i]");
        assert!(counted.nested && counted.in_loop && counted.constant_bound);
        // An array in an array, in a loop to a variable bound.
        let rows = at(18).expect("rows[0][i]");
        assert!(
            rows.nested && rows.in_loop && !rows.constant_bound,
            "{rows:?}"
        );
        // A private array of its own, and the storage buffer, are not.
        assert!(!at(19).expect("kept[i]").nested);
        // A counted loop inside another, its counter set by a store.
        let inner = at(21).expect("pair.a[j]");
        assert!(inner.nested && inner.constant_bound, "{inner:?}");
        assert!(at(24).is_none(), "{found:?}");
        assert_eq!(unaddressable_writes(SHADER).len(), 4, "{found:?}");
    }

    const COMPONENTS: &str = "
fn through(p: ptr<function, vec4<f32>>, k: i32) {
    (*p)[k] = 1.0;
}
@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    var v = vec4<f32>(0.0);
    var m = mat2x2<f32>();
    let n = i32(id.x);
    for (var k = 0; k < 4; k++) {
        v[k] = 1.0;
    }
    v[n] = 2.0;
    for (var k = 0; k < n; k++) {
        m[k] = vec2<f32>(1.0);
    }
    m[1][n] = 3.0;
    through(&v, n);
}
";

    #[test]
    fn component_writes_need_a_counted_loop() {
        let found = dynamic_array_writes(COMPONENTS);
        let at = |line| found.iter().find(|w| w.line == line).cloned();
        let bad = unaddressable_writes(COMPONENTS);
        let flagged = |line| bad.iter().any(|w| w.line == line);
        // A vector's component in a counted loop: FXC unrolls it.
        let counted = at(11).expect("v[k]");
        assert!(counted.component && !counted.nested && counted.constant_bound);
        assert!(!flagged(11), "{bad:?}");
        // Outside a loop, and a matrix's column in a loop to a variable
        // bound: X3500.
        assert!(flagged(13) && flagged(15), "{found:?}");
        // A matrix's column's component.
        assert!(at(17).expect("m[1][n]").component && flagged(17));
        // Through a pointer argument.
        assert!(at(3).expect("(*p)[k]").component && flagged(3));
        assert_eq!(bad.len(), 4, "{found:?}");
    }

    /// The two shapes FXC refused in issue 600's second round, and
    /// their rewrites: Lens blur's `pp_frame`, a loop to `min(y0 + 2,
    /// h)` around a call that reaches a component write, and
    /// Markesteijn's `output`, a component write in a counted loop in
    /// one to a uniform.
    const AROUND: &str = "
@group(0) @binding(0) var<storage, read_write> out: array<f32>;
@group(0) @binding(1) var<uniform> n: vec4<i32>;
fn premultiply(v: vec4<f32>, a: f32) -> vec4<f32> {
    var o = vec4<f32>(0.0);
    for (var c = 0; c < 4; c += 1) {
        o[c] = v[c] * a;
    }
    return o;
}
fn fill(x: i32) -> vec4<f32> {
    return premultiply(vec4<f32>(f32(x)), 0.5);
}
@compute @workgroup_size(1)
fn frame(@builtin(global_invocation_id) id: vec3<u32>) {
    let y0 = 2 * i32(id.y);
    var s = vec4<f32>(0.0);
    for (var yy = y0; yy < min(y0 + 2, n.x); yy += 1) {
        s += fill(yy);
    }
    for (var dy = 0; dy < 2; dy += 1) {
        if y0 + dy < n.x { s += fill(y0 + dy); }
    }
    var avg = vec3<f32>(0.0);
    for (var d = 0; d < n.y; d++) {
        for (var c = 0; c < 3; c++) {
            avg[c] = avg[c] + 1.0;
        }
    }
    out[0] = s.x + avg.x;
}
";

    #[test]
    fn every_loop_around_a_component_write_must_count() {
        let found = dynamic_array_writes(AROUND);
        let at = |line| found.iter().find(|w| w.line == line).cloned();
        let bad = unaddressable_writes(AROUND);
        let flagged = |line| bad.iter().any(|w| w.line == line);
        // The write itself, in its own counted loop.
        let own = at(7).expect("o[c]");
        assert!(own.component && own.every_bound && !flagged(7), "{own:?}");
        // A call outside any loop is no unrolling.
        assert!(at(12).is_none(), "{found:?}");
        // A call to a loop's variable bound reaches the write through
        // another function: `pp_frame` as it was.
        let call = at(19).expect("fill(yy)");
        assert_eq!(call.through.as_deref(), Some("fill"));
        assert!(!call.every_bound && flagged(19), "{call:?}");
        // The same in a counted loop, the bound a test inside.
        assert!(at(22).expect("fill(y0 + dy)").every_bound && !flagged(22));
        // A counted loop in one to a uniform: `output` as it was.
        let inner = at(27).expect("avg[c]");
        assert!(inner.constant_bound && !inner.every_bound && flagged(27));
        assert_eq!(bad.len(), 2, "{bad:?}");
    }

    /// Component writes in counted loops, by indices that are their
    /// counters and indices that are not.
    const INDICES: &str = "
@group(0) @binding(0) var<storage, read_write> out: array<f32>;
@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    var v = vec4<f32>(0.0);
    var m = mat4x4<f32>();
    var own: array<vec4<f32>, 8>;
    let n = i32(id.x);
    var j = 0;
    for (var k = 0; k < 4; k++) {
        v[k] = 1.0;
        v[n] = 1.0;
        v[k + n] = 1.0;
        v[j] = 1.0;
        own[n][k] = 1.0;
    }
    for (var k = 0; k < 3; k++) {
        v[k + 1] = 1.0;
        v[u32(3 - k)] = 1.0;
        for (var l = 0; l < 4; l++) {
            v[k] = 1.0;
            v[l] = 1.0;
            m[k][l] = 1.0;
            m[k][n] = 1.0;
            m[n][l] = 1.0;
        }
    }
    out[0] = v.x + m[0].x + own[0].x;
}
";

    #[test]
    fn a_component_write_is_by_the_loops_own_counter() {
        let found = dynamic_array_writes(INDICES);
        let lines: Vec<u32> = unaddressable_writes(INDICES)
            .iter()
            .map(|w| w.line)
            .collect();
        // `n`, `n` added to the counter, a variable no loop counts, and
        // a column or a component by `n` beside a counter. Not either
        // counter of two loops, nor a counter with constants, nor an
        // array of its own by `n`, which FXC addresses.
        assert_eq!(lines, [12, 13, 14, 24, 25], "{found:#?}");
    }

    /// The loops FXC was seen to drop (X3557, a constant 0 stored for
    /// the count) and those it was seen to keep, compiled from HLSL of
    /// the same shape with `fxc /T cs_5_1 /Ges` from the Windows SDK
    /// 10.0.26100, and the rewrite in Markesteijn's `homogeneity`
    /// (#808).
    const LOOPS: &str = "
@group(0) @binding(0) var<storage, read_write> out: array<u32>;
@group(0) @binding(1) var<uniform> n: u32;
@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let y = id.y;
    var count = 0u;
    for (var r = y - 1u; r <= y + 1u; r++) { count += 1u; }
    for (var r = id.y - 1u; r < id.y + 2u; r++) { count += 1u; }
    for (var r = y - 1u; r <= y; r++) { count += 1u; }
    for (var r = n - 1u; r <= n + 1u; r++) { count += 1u; }
    for (var r = y + 1u; r > y - 2u; r--) { count += 1u; }
    for (var d = 0u; d < n; d++) {
        for (var c = y - 2u; c <= y + 2u; c++) { count += 1u; }
    }
    for (var r = y; r <= y + 2u; r++) { count += 1u; }
    for (var r = y + 1u; r <= y + 3u; r++) { count += 1u; }
    for (var r = y - 1u; r <= n; r++) { count += 1u; }
    for (var r = y - 1u; r <= id.x + 1u; r++) { count += 1u; }
    for (var r = y - 1u; r != y + 2u; r++) { count += 1u; }
    for (var r = i32(y) - 1; r <= i32(y) + 1; r++) { count += 1u; }
    for (var r = 0u; r <= y + 1u; r++) { count += 1u; }
    for (var r = y - 1u; r <= 5u; r++) { count += 1u; }
    for (var r = y - n; r <= y + n; r++) { count += 1u; }
    for (var r = y * 2u - 1u; r <= y * 2u + 1u; r++) { count += 1u; }
    for (var r = 0u; r < 3u; r++) { count += out[y + r - 1u]; }
    out[0] = count;
}
";

    #[test]
    fn loops_fxc_drops_are_found() {
        let lines: Vec<u32> = dropped_loops(LOOPS).iter().map(|l| l.line).collect();
        // From `y - k` to `y + m`, to `y`, from `y + k` down to
        // `y - m`, over a uniform, and one in another loop, its counter
        // set by a store. And from `y * 2u - 1u` to `y * 2u + 1u`,
        // which FXC counts right: the check holds every base to it.
        assert_eq!(lines, [8, 9, 10, 11, 12, 14, 25], "{lines:?}");
        assert!(dropped_loops(LOOPS).iter().all(|l| l.function == "main"));
    }

    /// Every module this crate builds, as it builds it, by the files it
    /// is built from.
    fn shipped() -> Vec<(Vec<&'static str>, String)> {
        let mut out: Vec<(Vec<&'static str>, String)> = [
            ("burst_splat.wgsl", include_str!("burst_splat.wgsl")),
            ("burst_tileflow.wgsl", include_str!("burst_tileflow.wgsl")),
            ("ca_xtrans.wgsl", include_str!("ca_xtrans.wgsl")),
            ("defringe.wgsl", include_str!("defringe.wgsl")),
            ("film.wgsl", include_str!("film.wgsl")),
            ("denoise.wgsl", include_str!("denoise.wgsl")),
            ("lens.wgsl", include_str!("lens.wgsl")),
            ("shrink.wgsl", include_str!("shrink.wgsl")),
            ("xtrans.wgsl", include_str!("xtrans.wgsl")),
            ("sharpen_planes.wgsl", include_str!("sharpen_planes.wgsl")),
            ("sharpen_tiles.wgsl", include_str!("sharpen_tiles.wgsl")),
        ]
        .into_iter()
        .map(|(n, s)| (vec![n], s.to_string()))
        .collect();
        for (name, source) in [
            ("dehaze.wgsl", with_halves!("dehaze.wgsl")),
            ("effects.wgsl", with_halves!("effects.wgsl")),
            ("lens_blur.wgsl", with_halves!("lens_blur.wgsl")),
            ("local_contrast.wgsl", with_halves!("local_contrast.wgsl")),
            ("sharpen_apply.wgsl", with_halves!("sharpen_apply.wgsl")),
        ] {
            out.push((vec!["half.wgsl", name], source.to_string()));
        }
        out.push((vec!["ca.wgsl"], crate::ca::source()));
        out.push((
            vec!["demosaic.wgsl", "rcd.wgsl", "vng4.wgsl", "dual.wgsl"],
            crate::demosaic::source(),
        ));
        out.push((
            vec!["xtrans_blend.wgsl", "dual.wgsl"],
            crate::xtrans_blend::source(),
        ));
        out.push((vec!["amaze.wgsl"], crate::amaze::source()));
        out.push((
            vec!["film.wgsl", "film_frame.wgsl"],
            crate::film_frame::source(),
        ));
        for (_, source) in crate::mimizan::tests::sources() {
            let file = if source.contains("fn transform") {
                "mimizan_fft.wgsl"
            } else if source.contains("fn solve(") {
                "mimizan_solve.wgsl"
            } else {
                "mimizan.wgsl"
            };
            out.push((vec![file], source));
        }
        for factor in 1..=crate::dehaze::MAX_UNROLLED_FACTOR {
            out.push((vec!["dehaze_sums.wgsl"], crate::dehaze::sums_source(factor)));
        }
        for radius in [1, 4, 16] {
            use crate::local_contrast as lc;
            out.push((vec!["local_contrast_box.wgsl"], lc::box_source(radius)));
            out.push((
                vec!["local_contrast_fused_box.wgsl"],
                lc::fused_box_source(radius),
            ));
            out.push((
                vec!["local_contrast_fused_moments.wgsl"],
                lc::fused_moments_source(radius),
            ));
        }
        for half in [1, 3, 8] {
            let patch = crate::sharpen::patch_for(half, 64);
            out.push((
                vec!["sharpen_iterate.wgsl"],
                crate::sharpen::iterate_source(half, patch),
            ));
        }
        out
    }

    /// Every `.wgsl` file under `dir`, by name.
    fn wgsl_files(dir: &std::path::Path) -> Vec<String> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(dir).expect("the source folder") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                out.extend(wgsl_files(&path));
            } else if path.extension().is_some_and(|e| e == "wgsl") {
                out.push(path.file_name().unwrap().to_string_lossy().into_owned());
            }
        }
        out
    }

    /// No shader of the engine's writes where FXC cannot (issue 600):
    /// its ops run on a DX12 device as the window's do. Every shader
    /// file in the crate is in [`shipped`], so a new one is not missed.
    #[test]
    fn no_shader_writes_where_fxc_cannot() {
        let listed: Vec<&str> = shipped().iter().flat_map(|(f, _)| f.clone()).collect();
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        for file in wgsl_files(&src) {
            assert!(
                listed.contains(&file.as_str()),
                "{file} is not in the check's list (`shipped`)"
            );
        }
        let mut bad = Vec::new();
        for (files, source) in shipped() {
            for w in unaddressable_writes(&source) {
                bad.push(format!("{}:{} in {}", files.join("+"), w.line, w.function));
            }
        }
        assert!(bad.is_empty(), "writes FXC cannot compile: {bad:#?}");
    }

    /// No shader of the engine's has a loop FXC drops (#808): on a DX12
    /// device without `dxcompiler.dll` it would run as if the loop were
    /// not there, and no test on Vulkan sees it.
    #[test]
    fn no_shader_has_a_loop_fxc_drops() {
        let mut bad = Vec::new();
        for (files, source) in shipped() {
            for l in dropped_loops(&source) {
                bad.push(format!("{}:{} in {}", files.join("+"), l.line, l.function));
            }
        }
        assert!(bad.is_empty(), "loops FXC drops: {bad:#?}");
    }
}
