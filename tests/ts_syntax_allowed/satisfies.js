// `satisfies` works here without setting any option.
1 satisfies number; // OK — feature is enabled (no `unsupported-syntax` error)
"hello" satisfies number; // ERROR: string is not a number — the subtype check still runs
