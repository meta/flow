// Default (`experimental.ban_literal_dictionary_keys` off): literal dictionary keys are allowed.
type Single = {[key: 'a']: number}; // ok
type Union = {[key: 'a' | 'b']: number}; // ok
interface I {
  [key: 1 | 2]: string; // ok
}
declare class C {
  [key: true]: boolean; // ok
}
