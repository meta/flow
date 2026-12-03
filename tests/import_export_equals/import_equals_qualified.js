import Foo = require("./export_assignment");
export import Bar = Foo.x;
declare const y: Bar; // ERROR: `Bar` is the value `Foo.x`
