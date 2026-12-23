// @flow

export const kind = 'a';
export const action = {kind, kinds: [kind, 1], nested: {kind}} as const;
