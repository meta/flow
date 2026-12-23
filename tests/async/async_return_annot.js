type P = Promise<number>;

async function throws_void(): void { // error
  await 1;
  throw new Error();
}

async function empty_void(): void {} // error

async function throws_number(): number { // error
  throw new Error();
}

async function throws_promise(): Promise<void> { // ok
  throw new Error();
}

async function empty_promise(): Promise<void> {} // ok

async function throws_alias(): P { // ok
  throw new Error();
}

async function throws_any(): any { // ok
  throw new Error();
}

class C {
  async throws_void(): void { // error
    throw new Error();
  }
  async throws_promise(): Promise<void> { // ok
    throw new Error();
  }
}

const throws_arrow = async (): void => { // error
  throw new Error();
};

const empty_arrow = async (): Promise<void> => {}; // ok
