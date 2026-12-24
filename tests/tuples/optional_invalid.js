type InvalidReqAfterOpt = [a: number, b?: string, c: string]; // ERROR
type InvalidReqAfterOptMultiple = [a: number, b?: string, c: string, d: boolean]; // ERROR
