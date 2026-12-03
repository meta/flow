export type ExportedStore<S> = interface {getState(): S, subscribe(listener: () => void): void};
export type ExportedBuilder<T> = interface {set(v: T): this, build(): T};
