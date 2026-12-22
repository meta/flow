export function exportedFn(): typeof arguments {
  return arguments;
}

export declare function exportedDeclFn(): typeof arguments;

export const exportedArrow = (): typeof arguments => (null as any); // error: cannot-resolve-name

export class ExportedClass {
  get x(): typeof arguments {
    return arguments;
  }
  set x(_v: typeof arguments) {}
}

export const exportedObj = {
  get y(): typeof arguments {
    return arguments;
  },
  set y(_v: typeof arguments) {},
};
