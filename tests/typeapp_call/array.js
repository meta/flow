var arr = new Array<string>(10); // TODO: also support empty args
arr[0] = 0; // error: number ~> string

function testMatchIndex(s: string, re: RegExp) {
  const m = s.match(re);
  if (m !== null) {
    new Array<number>(
      m.index, // error: undefined ~> number anchored on m.index
    );
  }
}
