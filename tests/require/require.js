/* @flow */

function takesANumber(num: number): void {}
function takesAString(str: string): void {}

// haste module
var A = require("A");
takesANumber(A.numberValue);
takesAString(A.numberValue);

// File path
var B = require("./B");
takesANumber(B.numberValue);
takesAString(B.numberValue);

// ok
require("C");

// ok, haste module can be required relatively
require("./D");

// E exports an object with a numVal property
var E = require('./E');
var e_1: number = E.numberValue;
E.stringValue; // Error: The E exports obj has no 'stringValue' property

// We require that the param passed to require() be a string literal to support
// guaranteed static extraction
var a = './E';
require(a); // Error: Param must be string literal
require(`./E`); // template literals are ok...
require(`${'./E'}`); // error: but only if they have no expressions

// Non-direct uses of `require` require a libdef declaring `require`
require.call(null, "DoesNotExist"); // Error: cannot-resolve-name
