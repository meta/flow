declare module 'flow-es' {
  declare export function f(): number;
}

declare module 'flow-star' {
  declare export * from 'flow-es';
}
