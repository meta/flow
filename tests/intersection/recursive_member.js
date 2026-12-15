// A member that expands back into its intersection is cut off where the intersection is concretized.
type Id<X> = X;
type Self<X> = Id<Self<X>> & {a: 1, ...};
type Growing<X> = Id<Growing<X[]>> & {a: 1, ...};

declare const self: Self<string>;
self + 1;
declare const maybeSelf: ?Self<string>;
maybeSelf?.a;

declare const growing: Growing<string>;
Object.assign({}, growing);

type SelfKey<X> = Id<SelfKey<X>> & 'a';
declare const selfKey: SelfKey<string>;
self[selfKey];
self['a'] = 1;
growing['toString']();
if (self.a) {}
if (growing.b) {}
