// @flow

import {chain, genericChain} from './chain';

declare const x: any;
chain(1, x, x, x, x, x, x, x, x, x, x, x, x, x, x, x, x, x, x, x, x, x, x, x, x); // ok
genericChain(1, x, x, x, x, x, x, x, x, x, x, x, x, x, x, x, x, x, x, x, x, x, x, x, x); // ok
