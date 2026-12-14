declare const foo: number; // error: illegally shadowed by common/JsFlowConflict1.js.flow
export default foo;

declare export class Bar {}
