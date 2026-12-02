declare module "node:url" {
  interface URL {
    href: string;
  }
  var URL: {
    new (input: string): URL;
  };
}

declare module "node:child_process" {
  // Like TypeScript, an import names every meaning of the export: `URL` is the
  // interface in a type position and the var in a value position
  import { URL } from "node:url";
  function fork(modulePath: string | URL): void;
  const cwd: URL;
  const URLConstructor: typeof URL;
}
