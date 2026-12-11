/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import cluster from 'cluster-like';
import * as clusterStar from 'cluster-like';
import type { Cluster, WorkerOptions } from 'cluster-like';
import type { Cluster as NodeCluster } from 'node:cluster-like';
import rev from 'reverse-order';
import type { First, Second } from 'reverse-order';
import { outer } from 'nested-var-ns';
import { webcrypto } from 'crypto-like';
import A = require('mutual-var-ns');
import pkg = require('./cjs_var');

// export = <var> forwards both value type and sibling namespace types
const c1: Cluster = cluster;
const c2: NodeCluster = cluster;
const c3: cluster.Cluster = cluster;
const c4: clusterStar.Cluster = cluster;
const c5: import('cluster-like').Cluster = cluster;
const wo: WorkerOptions = { exec: 'worker.js' };
const wo2: cluster.WorkerOptions = wo;
const isPrimary: boolean = cluster.isPrimary;
const badPrimary: string = cluster.isPrimary; // ERROR: boolean ~> string
const badClusterBare: cluster = cluster; // ERROR: value-as-type

// Reverse order + multiple reopened type-only namespaces
const r1: First = rev;
const r2: rev.First = rev;
const r3: Second = { b: 'ok' };
const r4: rev.Second = r3;
const rVal: number = rev.a;
const badRevVal: string = rev.a; // ERROR: number ~> string
const badRevBare: rev = rev; // ERROR: value-as-type

// Nested namespace + const
const okDeep: outer.inner.Deep = outer.inner;
const okDeepFlag: boolean = outer.inner.flag;
const badDeepFlag: string = outer.inner.flag; // ERROR: boolean ~> string

// Value import directly provides merged namespace types
const okKey: webcrypto.CryptoKey = { algorithm: 'SHA-256' };
const badKey2: webcrypto.CryptoKey = { algorithm: 1 }; // ERROR: number ~> string

// Mutual recursion across two var+namespace pairs
const okMutualVal: string = A.t;
const okMutualType: A.U = { u: 1 };
const badMutualVal: number = A.t; // ERROR: string ~> number
const badMutualBare: A = A; // ERROR: value-as-type

// Standalone .d.ts with export = <var>
const okPkg: pkg.Opts = pkg;
const okPkgVal: number = pkg.n;
const badPkgVal: string = pkg.n; // ERROR: number ~> string
const badPkgBare: pkg = pkg; // ERROR: value-as-type

export {
    c1,
    c2,
    c3,
    c4,
    c5,
    wo,
    wo2,
    isPrimary,
    badPrimary,
    badClusterBare,
    r1,
    r2,
    r3,
    r4,
    rVal,
    badRevVal,
    badRevBare,
    okDeep,
    okDeepFlag,
    badDeepFlag,
    okKey,
    badKey2,
    okMutualVal,
    okMutualType,
    badMutualVal,
    badMutualBare,
    okPkg,
    okPkgVal,
    badPkgVal,
    badPkgBare,
};
