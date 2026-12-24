declare function foo<TArguments extends ReadonlyArray<{foo: 'a'}>, TReturn>(
    implementation?: (...args: TArguments) => TReturn,
  ): (...args: TArguments) => TReturn

type Config<Return> = {
  readonly control:  () => {foo: 'a'},
  readonly areEqual: (control: Return, test: Return) => boolean,
};

declare function bar(config: Config<{foo: 'a'}>) : void

bar({
  control: () => ({foo: 'a'}),
  areEqual : foo((control, test) => control.foo === test.foo),
});

let x = [3, 4] as const;
let y = [3, "a"] as const;
let z = ["a"] as const;

([...x] as const)[0] as 3;
([...x] as const)[1] as 4;
([...x, ...z] as const)[0] as 3;
([...x, ...z] as const)[1] as 4;
([...x, ...z] as const)[2] as "a";
([...x, ...y] as const)[0] as 3;
([...x, ...y] as const)[1] as 4;
([...x, ...y] as const)[2] as 3;
([...x, ...y] as const)[3] as "a";
([...x, ...y, ...z] as const)[0] as 3;
([...x, ...y, ...z] as const)[1] as 4;
([...x, ...y, ...z] as const)[2] as 3;
([...x, ...y, ...z] as const)[3] as "a";
([...x, ...y, ...z] as const)[4] as "a";

([...z, ...z] as const)[0] as "a";
([...z, ...z] as const)[1] as "a";

([...x, ...[3, 4]] as const)[0] as 3;
([...x, ...[3, 4]] as const)[1] as 4;

([...x, ...x] as const)[0] as 3;
([...x, ...x] as const)[1] as 4;

([...x, ...x, ...y] as const)[0] as 3;
([...x, ...x, ...y] as const)[1] as 4;
([...x, ...x, 1] as const)[0] as 3;

let three = 3 as const;
let a = [three, three] as const;
let b = [three, 4] as const;
([...a, ...b] as const)[0] as 3;
([...a, ...b] as const)[1] as 3;
([...a, ...b] as const)[2] as 3;
([...a, ...b] as const)[3] as 4;

function foo(a: [1,2,3], b: [4,5,6]): [1,2,3,4,5,6] {
  return [...a, ...b];
}

function bar(a: [1,2,3], b: [4,5,6]): [1,2,3,1,2,3] {
  return [...a, ...a];
}

let emp = [];
emp.push(42);
[...emp] as Array<string>; // error
