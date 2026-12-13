declare function keyMirror<O>(o: O): $KeyMirror<O>;

var o = keyMirror({
  FOO: null,
  BAR: null,
});

o.FOO as 'FOO'; // ok
o.FOO as 'BAR'; // error, 'FOO' incompatible with 'BAR'


export type Props = Readonly<{
  a?: string,
  b?: string,
}>;

type KeyMirroredProps = Readonly<$KeyMirror<Props>>;

export type SpreadKeyMirroredProps = Readonly<{
  ...$Exact<KeyMirroredProps>,
}>;

// The following should be okay, since KeyMirroredProps should behave just like
// `Readonly<$ObjMapi<Props, <K>(K) => K>>` that preserves the optionality of the
// properties.
({b: 'b'} as SpreadKeyMirroredProps);

declare const badKeyMirror: $KeyMirror<1>;
badKeyMirror.f; // error

declare const intersectionKeyMirror: $KeyMirror<number & {a: 1}>;
intersectionKeyMirror.a as 'b'; // error, 'a' incompatible with 'b'

class K {}
declare const failedMemberKeyMirror: $KeyMirror<({a: 1} | K) & {b: 2}>;
failedMemberKeyMirror as {b: 'b'}; // ok, the failed first member mirrors nothing

type Id<X> = X;
type RecursiveMember<X> = Id<RecursiveMember<X>> & {a: 1, ...};
declare const recursiveMemberKeyMirror: $KeyMirror<RecursiveMember<string>>;
recursiveMemberKeyMirror as empty; // ok, the member that expands back is cut off
