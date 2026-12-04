type CElement<P, T extends Component<P>> = {type: T};
declare function createElement<P, T extends Component<P>>(): CElement<P, T>; // ok
declare class Component<P> {}
