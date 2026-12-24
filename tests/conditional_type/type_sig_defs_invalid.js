export type InferInReadOnly<T> = T extends readonly {x: infer U} ? U : T; // ERROR: readonly on non-tuple/non-array
