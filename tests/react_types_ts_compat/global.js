declare const html: React.DetailedReactHTMLElement<{readonly role: string}, HTMLDivElement>;
html as React.DetailedReactHTMLElement<{readonly role?: string}, HTMLElement>; // ok
html as React.DetailedReactHTMLElement<{readonly role: string}, HTMLInputElement>; // error

declare const comp: React.Component<{x: number}>;
comp.props.x as number; // ok
comp.props.x as string; // error

declare const gMouse: globalThis.React.MouseEvent<HTMLButtonElement>;
gMouse.clientX as number; // ok
gMouse.clientX as string; // error

React.createElement; // error: UMD global value access
