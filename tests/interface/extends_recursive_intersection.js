// The override check stops at an intersection member that keeps expanding to the intersection.

interface HasA { a: number }
type Id<X> = X;
type Same<X> = HasA & Id<Same<X>>;
type Growing<X> = HasA & Id<Growing<X[]>>;

interface ExtendsSame extends Same<string> { a: string } // Error: `string` is incompatible with `number`
interface ExtendsGrowing extends Growing<string> { a: string } // Error: `string` is incompatible with `number`
