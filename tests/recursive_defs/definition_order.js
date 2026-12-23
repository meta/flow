// @flow

// Definitions that depend on each other can be read in any order.
const handlers = {handle};
function handle(name: keyof typeof handlers): void {}
handlers.handle('handle'); // OK
handlers.handle('other'); // ERROR

const groups = {list: [visit]};
function visit(name: keyof typeof groups): void {}
groups.list[0]('list'); // OK
groups.list[0]('other'); // ERROR

count.step = 1;
const info = {step: count.step};
function count(name: keyof typeof info): void {}
info.step as number; // OK
info.step as string; // ERROR

const registry = {make};
function make(): void {}
make.registry = registry;
make.registry.make as () => void; // OK
make.registry.other; // ERROR

// So can values annotated with the `typeof` of such a definition.
const onSelect: typeof select = select;
const callbacks = {onSelect, list: [onSelect]};
function select(name: keyof typeof callbacks): void {}
callbacks.onSelect('list'); // OK
callbacks.list[0]('other'); // ERROR

const defaults: {run: typeof run} = {run};
function run(): void {}
run.defaults = defaults;
run.run = defaults.run;
run.run.defaults.run as () => void; // OK
run.run.defaults.other; // ERROR

// The literal type of a constant is still widened in an object.
const kind = 'a';
const action = {kind, reduce};
function reduce(kind: typeof action.kind): void {}
action.reduce('b'); // OK
action.kind as 'a'; // ERROR

// These need their own types.
declare const first: typeof second;
const second = {x: first.x}; // ERROR
declare const third: typeof fourth;
const fourth = {x: third}; // ERROR
