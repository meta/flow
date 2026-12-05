declare module '*' {
  declare export type StarType = number;
  declare export default 'star';
}

declare module '*.css' {
  declare export default 'css';
}

declare module 'a*b*c' { // ERROR: multiple wildcards (must not shadow '*')
  declare export default number;
}
