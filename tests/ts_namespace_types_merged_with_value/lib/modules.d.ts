/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

// A namespace with only types merges with a value of the same name
declare module "crypto-like" {
    const webcrypto: webcrypto.Crypto;
    namespace webcrypto {
        interface Crypto {
            subtle: number;
        }
        interface CryptoKey {
            algorithm: string;
        }
    }
    function isCryptoKey(object: unknown): object is webcrypto.CryptoKey;
}

declare const globalValue: globalValue.Shape;
declare namespace globalValue {
    interface Shape {
        size: number;
    }
}

declare module "node:cluster-like" {
    namespace cluster {
        interface Cluster {
            isPrimary: boolean;
        }
        interface WorkerOptions {
            exec?: string;
        }
    }
    var cluster: cluster.Cluster;
    export = cluster;
}

declare module "cluster-like" {
    import cluster = require("node:cluster-like");
    export = cluster;
}

declare module "reverse-order" {
    var rev: rev.First;
    namespace rev {
        interface First {
            a: number;
        }
    }
    namespace rev {
        interface Second {
            b: string;
        }
    }
    export = rev;
}

declare module "nested-var-ns" {
    namespace outer {
        export namespace inner {
            export interface Deep {
                flag: boolean;
            }
        }
        export const inner: inner.Deep;
    }
    export { outer };
}

declare module "mutual-var-ns" {
    namespace A {
        interface U {
            u: number;
        }
    }
    namespace B {
        interface T {
            t: string;
        }
    }
    var A: B.T;
    var B: A.U;
    export = A;
}
