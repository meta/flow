import {
  exportedFn,
  exportedDeclFn,
  ExportedClass,
  exportedObj,
} from './exports';
import {exportedTypeAlias} from './exports_type_alias';

exportedFn() as IArguments; // ok
exportedFn().length as number; // ok
exportedFn().forEach(() => {}); // error: prop-missing

exportedDeclFn() as IArguments; // ok
exportedDeclFn().forEach(() => {}); // error: prop-missing

const ec = new ExportedClass();
ec.x as IArguments; // ok
ec.x.forEach(() => {}); // error: prop-missing

exportedObj.y as IArguments; // ok
exportedObj.y.forEach(() => {}); // error: prop-missing

exportedTypeAlias('ok') as string; // ok
exportedTypeAlias(123); // error: number ~> string
