const SynthesizableObject = {
  foo() { SynthesizableObject.foo(); this; }, // Methods bind object `this`.
  arrow: () => { this; }, // Arrow functions don't bind this.
  // Function expression bind `this`, regardless of whether it is annotated.
  fun_expr: function (this: unknown) { this },
}
