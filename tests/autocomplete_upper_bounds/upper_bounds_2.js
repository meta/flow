//@flow

type Union =
| 'foo'
| 'bar'
| 'baz'

declare const f : (x: Union) => void

f('
// ^
