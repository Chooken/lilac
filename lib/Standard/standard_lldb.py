"""How lldb shows Standard's types, as `standard.natvis` says it for Windows'
debuggers.

`lilac build` writes a file that loads this one (`link.lldb` in `lilac.toml`):

    command script import build/debug/obj/lilac_<name>.py

It reads private fields, so a change to one needs one here. Names are as Lilac
writes them (`Standard.Collections.List[Standard.Int]`), and spelled as C++ in a
PDB (`Standard::Collections::List<Standard::Int>`).
"""
import lldb

CATEGORY = 'lilac'
MOST_CHILDREN = 1000
# The slots in a group of a `Map` (`Collections/map.lilac`).
GROUP_SLOTS = 8


# ---- reading values ------------------------------------------------------------


def field(value, *names):
    """The field a path of names leads to, past what other formatters show."""
    value = value.GetNonSyntheticValue()
    for name in names:
        value = value.GetChildMemberWithName(name).GetNonSyntheticValue()
    return value


def number(value, *names):
    """The number a `Uint` or raw value at `names` holds."""
    value = field(value, *names)
    data = value.GetChildMemberWithName('data')
    return (data if data.IsValid() else value).GetValueAsUnsigned(0)


def arguments(name):
    """The generic arguments in a type's name: `Map[A, B[C]]` has `A` and `B[C]`."""
    starts = [at for at in (name.find('['), name.find('<')) if at >= 0]
    found, depth, word = [], 0, ''
    for letter in name[min(starts) + 1:-1] if starts else '':
        depth += (letter in '[<(') - (letter in ']>)')
        if letter == ',' and depth == 0:
            found.append(word.strip())
            word = ''
        else:
            word += letter
    return found + [word.strip()] if word else found


def type_name(value):
    """The type's name, of what it points at for a reference."""
    kind = value.GetType()
    return (kind.GetPointeeType() if kind.IsPointerType() else kind).GetName()


def find_type(value, name):
    return value.GetTarget().FindFirstType(name)


def sibling_type(value, name, inner):
    """The type `name[inner]` next to that of `value`, spelled as its is."""
    own = type_name(value)
    if '::' in own:
        return find_type(value, f'{name.replace(".", "::")}<{",".join(inner)}>')
    return find_type(value, f'{name}[{", ".join(inner)}]')


def elements(memory):
    """Where a `Memory`'s elements start: after the two pointers of its header."""
    size = memory.GetTarget().GetAddressByteSize()
    return number(memory, 'block', 'address') + 2 * size


# ---- one line ---------------------------------------------------------------------


def signed(value, _):
    data = field(value, 'data')
    bits = 8 * data.GetByteSize()
    raw = data.GetValueAsUnsigned(0)
    return str(raw - (1 << bits) if raw >> (bits - 1) else raw)


def unsigned(value, _):
    return str(number(value))


def real(value, _):
    return field(value, 'data').GetValue()


def bits(value, _):
    data = field(value, 'data')
    return f'0b{data.GetValueAsUnsigned(0):0{8 * data.GetByteSize()}b}'


def boolean(value, _):
    return 'true' if number(value) else 'false'


def quoted(text):
    return '"' + text.replace('\\', '\\\\').replace('"', '\\"').replace('\n', '\\n') + '"'


def scalar(value, _):
    code = number(value, 'bits')
    return f"'{chr(code)}'" if code < 0x110000 else hex(code)


def text_at(value, address, count):
    """The text of `count` bytes there."""
    if count == 0:
        return '""'
    error = lldb.SBError()
    data = value.GetProcess().ReadMemory(address, min(count, 1 << 16), error)
    return quoted(data.decode('utf-8', 'replace')) if error.Success() else '(not readable)'


def string(value, _):
    layout = field(value, 'layout')
    if number(layout, 'tag') == 0:
        inline = field(layout, 'payload', 'Inline')
        return text_at(value, field(inline, 'buffer').GetLoadAddress(), number(inline, 'count'))
    heap = field(layout, 'payload', 'Heap')
    return text_at(value, elements(field(heap, 'memory')), number(heap, 'length'))


def character(value, _):
    return string(field(value, 'text'), None)


def counted(*names):
    return lambda value, _: f'count={number(value, *names)}'


def handle(value, _):
    return f'slot {number(value, "index")}, generation {number(value, "generation")}'


def boxed(value, _):
    return shown(field(value, 'data').Dereference())


def shared(value, _):
    target = field(value, 'ptr')
    if target.GetValueAsUnsigned(0) == 0:
        return 'empty'
    return f'{shown(field(target, "data"))} (owners: {number(target, "strong_references")})'


def shown(value):
    """A value as short as it goes."""
    value = value.GetDynamicValue(lldb.eNoDynamicValues)
    return value.GetSummary() or value.GetValue() or '{...}'


# ---- what is inside -----------------------------------------------------------------


class Children:
    """The children lldb asks for one by one; a type below fills in `found`, with
    a name and a value each."""

    def __init__(self, value, _):
        self.value = value
        self.found = []

    def update(self):
        self.found = []
        try:
            self.fill(self.value.GetNonSyntheticValue())
        except Exception as error:
            print(f'lilac: {type_name(self.value)}: {error}')
        return False

    def add(self, name, value):
        self.found.append((name, value))

    def at(self, name, address, kind):
        """The child `name` of type `kind` at `address`."""
        return self.value.CreateValueFromAddress(name, address, kind)

    def run(self, address, count, kind):
        """`count` children of type `kind` in a row."""
        for index in range(min(count, MOST_CHILDREN) if kind.IsValid() else 0):
            name = f'[{index}]'
            self.add(name, self.at(name, address + index * kind.GetByteSize(), kind))

    def num_children(self):
        return len(self.found)

    def has_children(self):
        return True

    def get_child_at_index(self, index):
        return self.found[index][1] if 0 <= index < len(self.found) else None

    def get_child_index(self, name):
        names = [found for found, _ in self.found]
        return names.index(name) if name in names else -1


class MemoryChildren(Children):
    def fill(self, value):
        kind = find_type(value, arguments(type_name(value))[0])
        self.run(elements(value), number(value, 'count'), kind)


class ListChildren(Children):
    def fill(self, value):
        kind = find_type(value, arguments(type_name(value))[0])
        self.run(elements(field(value, 'data')), number(value, 'count'), kind)


class SliceChildren(Children):
    def fill(self, value):
        start = field(value, 'ptr')
        self.run(start.GetValueAsUnsigned(0), number(value, 'count'), start.GetType().GetPointeeType())


class MapChildren(Children):
    """`[key] = value`, or only the keys of a set."""

    def fill(self, value):
        keys = arguments(type_name(value))
        is_set = len(keys) == 1
        table = field(value, 'map') if is_set else value
        inner = arguments(type_name(table))
        kind = sibling_type(value, 'Standard.Collections.MapSlot', inner)
        group = sibling_type(value, 'Standard.Collections.MapGroup', inner)
        start = elements(field(table, 'data'))
        left = min(number(table, 'used'), MOST_CHILDREN)
        at = 0
        slots = number(table, 'data', 'count') * GROUP_SLOTS
        while kind.IsValid() and group.IsValid() and left > 0 and at < slots:
            own = self.at('group', start + at // GROUP_SLOTS * group.GetByteSize(), group)
            place = at % GROUP_SLOTS
            at += 1
            if number(own, 'tags') >> (8 * place) & 0x80 == 0:
                continue
            left -= 1
            first = field(own, 'slots').GetLoadAddress()
            slot = self.at('slot', first + place * kind.GetByteSize(), kind)
            key = slot.GetChildMemberWithName('key')
            name = f'[{len(self.found)}]' if is_set else f'[{shown(key)}]'
            kept = key if is_set else slot.GetChildMemberWithName('value')
            self.add(name, self.at(name, kept.GetLoadAddress(), kept.GetType()))


class PoolChildren(Children):
    def fill(self, value):
        kind = sibling_type(value, 'Standard.Collections.PoolSlot', arguments(type_name(value)))
        start = elements(field(value, 'slots', 'data'))
        for at in range(number(value, 'slots', 'count') if kind.IsValid() else 0):
            if len(self.found) == MOST_CHILDREN:
                break
            slot = self.at('slot', start + at * kind.GetByteSize(), kind)
            if number(slot, 'value', 'tag') == 1:
                kept = field(slot, 'value', 'payload', 'Some')
                self.add(f'[{at}]', self.at(f'[{at}]', kept.GetLoadAddress(), kept.GetType()))


class OwnedChildren(Children):
    """The fields of what a `Box` or a `Shared` owns."""

    def fill(self, value):
        data = value.GetChildMemberWithName('data')
        target = field(value, 'ptr')
        if data.IsValid():
            inside = data.Dereference()
        elif target.GetValueAsUnsigned(0) != 0:
            inside = target.GetChildMemberWithName('data')
        else:
            return
        for index in range(inside.GetNumChildren()):
            child = inside.GetChildAtIndex(index)
            self.add(child.GetName(), child)


# ---- registering ----------------------------------------------------------------------

SUMMARIES = [
    (signed, ['Int', 'Int8', 'Int16', 'Int32', 'Int64']),
    (unsigned, ['Uint', 'Uint8', 'Uint16', 'Uint32', 'Uint64']),
    (signed, ['Sync.AtomicInt', 'Sync.AtomicInt8', 'Sync.AtomicInt16', 'Sync.AtomicInt32',
              'Sync.AtomicInt64']),
    (unsigned, ['Sync.AtomicUint', 'Sync.AtomicUint8', 'Sync.AtomicUint16',
                'Sync.AtomicUint32', 'Sync.AtomicUint64']),
    (real, ['Float16', 'Float32', 'Float64']),
    (bits, ['Bits8', 'Bits16', 'Bits32', 'Bits64']),
    (boolean, ['Bool', 'Sync.AtomicBool']),
    (scalar, ['Scalar']),
    (string, ['String']),
    (character, ['Character']),
    (handle, ['Collections.Handle']),
]

# A type's summary, and the children it shows in place of its fields.
CONTAINERS = [
    ('Memory.Memory', counted('count'), MemoryChildren),
    ('UnsafeSlice', counted('count'), SliceChildren),
    ('Collections.List', counted('count'), ListChildren),
    ('Collections.Map', counted('used'), MapChildren),
    ('Collections.Set', counted('map', 'used'), MapChildren),
    ('Collections.Pool', counted('used'), PoolChildren),
    ('Box', boxed, OwnedChildren),
    ('Shared', shared, OwnedChildren),
]


def pattern(name):
    """Matches a type of `Standard` in either spelling, with any arguments."""
    return r'^Standard(\.|::)' + name.replace('.', r'(\.|::)') + r'([\[<].*)?$'


def __lldb_init_module(debugger, _):
    category = debugger.CreateCategory(CATEGORY)
    category = category if category.IsValid() else debugger.GetCategory(CATEGORY)

    def summarize(name, function, options):
        # lldb calls a function by its name in this module.
        known = f'summary_{len(globals())}'
        globals()[known] = function
        summary = lldb.SBTypeSummary.CreateWithFunctionName(f'{__name__}.{known}', options)
        category.AddTypeSummary(lldb.SBTypeNameSpecifier(pattern(name), True), summary)

    for function, names in SUMMARIES:
        for name in names:
            summarize(name, function, lldb.eTypeOptionHideChildren | lldb.eTypeOptionHideValue)
    for name, function, children in CONTAINERS:
        summarize(name, function, lldb.eTypeOptionHideValue)
        category.AddTypeSynthetic(
            lldb.SBTypeNameSpecifier(pattern(name), True),
            lldb.SBTypeSynthetic.CreateWithClassName(f'{__name__}.{children.__name__}'),
        )
    category.SetEnabled(True)
