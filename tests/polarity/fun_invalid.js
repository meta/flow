function func_decl<out T>(): void {} // error
const func_expr = function <out T>() {} // error
const arrow_expr = <out T>() => {} // error
const obj = { arg<out T>(): void {} } // error
