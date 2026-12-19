import {exportedObj, exportedSpread} from './exported';

exportedObj.m() as number; // ok
exportedObj.m() as string; // error: number ~> string
exportedObj.n(); // error: receiver incompatible with {y: string}
exportedSpread.m() as number; // ok

// Cross-file receiver soundness for `this`-using methods
const unboundM = exportedObj.m;
unboundM(); // error: standalone call missing receiver
const fnM: () => number = exportedObj.m; // error: receiver incompatible with unknown
const unboundSpreadM = exportedSpread.m;
unboundSpreadM(); // error: standalone call missing receiver
exportedObj.m.call(exportedObj) as number; // ok
exportedObj.m.call({}); // error: missing `x` and invalid-this-arg
const ifaceExported: interface {m(): number} = exportedObj; // ok
const okNoThis = exportedObj.noThis;
okNoThis() as number; // ok
