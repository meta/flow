export type Growing<T> = {child: ?{...Growing<Array<T>>}};
declare export var growing: Growing<number>;
