var APIKeys = require('./enum');
// object that maps "AGE" to "age", "NAME" to "name"

function foo(x: keyof typeof APIKeys) { }
foo("AGE");
foo("LOCATION"); // error

function bar(x: keyof {age: number}) { }
bar(APIKeys.AGE); // not an error: APIKeys.AGE = "age"
bar(APIKeys.NAME); // error: since "NAME" is not in the smaller enum

var object = {
  [APIKeys.AGE]: 123, // i.e., object.age = 123
  [APIKeys.NAME]: "FOO", // i.e., object.name = "FOO"
};

var age:number = object[APIKeys.AGE];
var name:number = object[APIKeys.NAME]; // error: object.name is a string

var indices = { red: 0 as const, green: 1, blue: 2 };
var tuple: [number, string, boolean] = [42, "hello", false];
var red:string = tuple[indices.red]; // error: tuple[0] is a number
