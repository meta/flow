const exportedBase = {x: 1};

export const exportedObj = {
  x: 1,
  m(): number {
    return this.x;
  },
  noThis(): number {
    return 42;
  },
  n(this: {y: string}): string {
    return this.y;
  },
};

export const exportedSpread = {
  ...exportedBase,
  m(): number {
    return this.x;
  },
};
