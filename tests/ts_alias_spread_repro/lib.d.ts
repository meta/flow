export type Spread<T1, T2> = Omit<T2, keyof T1> & T1;

export type SerializedTextNode = Spread<{text: string}, {type: string}>;
export type SerializedEmojiNode = Spread<{className: string}, SerializedTextNode>;

export type Callback<T> = ((x: T) => void) | null;
export type Fn<T> = (x: T) => void;
export type Box<T> = {v: T};
export type Maybe<T> = T | null | undefined;
export type WithId<T> = T & {id: string};
export type KeyOrNull<T> = keyof T | null;
export type Wrapped<T1, T2> = {v: Omit<T2, keyof T1> & T1};
export type Chain<T> = {value: T} & {next: Chain<{value: T}>};
export type CallbackAlias<T> = Callback<T>;
export type Store<S> = {getState(): S; subscribe(listener: (s: S) => void): void};
export type Pair<T> = [T, T];
export declare function spreadArgs<T1, T2>(x: Spread<T1, T2>): [T1, T2];
export declare function unwrap<T>(x: Maybe<T>): T;
export declare function withIdOf<T>(x: WithId<T>): T;

export type Fork<T> = {f: (x: T) => void; a: Fork<Grow<T>>; b: Fork<Grow<T>>};
export type Grow<T> = {g: (x: T) => void; c: Grow<Fork<T>>};
export type Ping<T> = {pong: Pong<T>; f: (x: T) => void};
export type Pong<T> = {ping: Ping<T>};

export type Atom<T> = {get: () => T; set: (v: T) => void};
export declare function atom<T>(init: T): Atom<T>;
export type Model<S, A> = {get: () => S; dispatch: (a: A) => void};
export declare function model<S, A>(s: S, a: A): Model<S, A>;
export type HOCProps<TProps extends {}, TKeys extends keyof TProps> = Omit<TProps, TKeys>;
export declare function withX<TProps extends {}, TKeys extends keyof TProps>(
  c: (p: TProps) => void,
  keys: ReadonlyArray<TKeys>,
): (p: HOCProps<TProps, TKeys>) => void;
