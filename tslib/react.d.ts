/*
    MIT License

    Copyright (c) Microsoft Corporation.

    Permission is hereby granted, free of charge, to any person obtaining a copy
    of this software and associated documentation files (the "Software"), to deal
    in the Software without restriction, including without limitation the rights
    to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
    copies of the Software, and to permit persons to whom the Software is
    furnished to do so, subject to the following conditions:

    The above copyright notice and this permission notice shall be included in all
    copies or substantial portions of the Software.

    THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
    IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
    FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
    AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
    LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
    OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
    SOFTWARE
*/

// Declarations from @types/react 19.3.0:
// https://registry.npmjs.org/@types/react/-/react-19.3.0.tgz

declare namespace React {
    interface UntrackedReactPromise<T> extends PromiseLike<T> {
        status?: void;
    }

    export interface PendingReactPromise<T> extends PromiseLike<T> {
        status: "pending";
    }

    export interface FulfilledReactPromise<T> extends PromiseLike<T> {
        status: "fulfilled";
        value: T;
    }

    export interface RejectedReactPromise<T> extends PromiseLike<T> {
        status: "rejected";
        reason: unknown;
    }

    export type ReactPromise<T> =
        | UntrackedReactPromise<T>
        | PendingReactPromise<T>
        | FulfilledReactPromise<T>
        | RejectedReactPromise<T>;

    /**
     * A registry of renderer-specific {@link Usable} types.
     *
     * Renderers (e.g. `react-dom`) augment this interface via `declare module "react"`,
     * adding an entry keyed by a renderer-specific string whose type becomes a valid
     * argument to {@link use}. Only renderers should augment this interface.
     */
    export interface RendererUsable<T> {}

    export type Usable<T> = ReactPromise<T> | Context<T> | RendererUsable<T>[keyof RendererUsable<T>];

    export {};
}
