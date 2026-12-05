import type {
  MultiExhaustiveDisjoint,
  MultiExhaustiveIncomparable,
  MultiExhaustiveMixedReadable,
  MultiExhaustiveSpecific,
  MultiExhaustiveWriteOnly,
} from './lookup_defs';

// Exhaustiveness with multiple indexers: most-specific selection
{
  declare const o: MultiExhaustiveSpecific;

  // Key '0' resolves via most-specific [number]: 'num' (not [string]: 'str')
  const a: number = match (o) {
    {'0': 'num', ...} => 1,
    {...} => 2,
  }; // OK

  const b: number = match (o) {
    {'foo': 'str', ...} => 1,
    {...} => 2,
  }; // OK

  const c: number = match (o) {
    {'0': 'str', ...} => 1, // ERROR: unused pattern ('str' unreachable for key '0')
    {...} => 2,
  };

  const d: number = match (o) {
    {'foo': 'num', ...} => 1, // ERROR: unused pattern ('num' unreachable for key 'foo')
    {...} => 2,
  };
}

// Exhaustiveness with incomparable matching indexers: intersects readable values
{
  declare const o: MultiExhaustiveIncomparable;

  const a: number = match (o) {
    {'b': const v, ...} => (v.a as 'x', v.b as 'y', 1),
    {...} => 2,
  }; // OK: 'b' has intersected type {a: 'x', ...} & {b: 'y', ...}

  const b: number = match (o) {
    {'b': {a: 'x', ...}, ...} => 1,
    {...} => 2,
  }; // OK

  const c: number = match (o) {
    {'b': {a: 'wrong', ...}, ...} => 1, // ERROR: unused pattern
    {...} => 2,
  };

  // One write-only and one readable incomparable indexer: only readable value is matched
  declare const m: MultiExhaustiveMixedReadable;
  const d: number = match (m) {
    {'b': 'readable', ...} => 1,
    {...} => 2,
  }; // OK

  const e: number = match (m) {
    {'b': 'writeonly', ...} => 1, // ERROR: unused pattern (write-only value excluded)
    {...} => 2,
  };
}

// Exhaustiveness with write-only more-specific indexer & missing key
{
  declare const w: MultiExhaustiveWriteOnly;
  const a: number = match (w) {
    {'0': 'num', ...} => 1, // ERROR: write-only indexer
    {...} => 2,
  };

  declare const d: MultiExhaustiveDisjoint;
  const b: number = match (d) {
    {'foo': _, ...} => 1, // ERROR: property 'foo' does not exist
    {...} => 2,
  };
}
