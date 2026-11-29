// Errors should always point to the components. This is a regression test to
// make sure we don't ruin reason locations that go through EvalTs.

const React = require('react');

declare function HOC<
  Props extends {},
  TComponent extends React.ComponentType<Props>,
>(
  Component: TComponent,
): React.ComponentType<
   Omit<React.ComponentProps<TComponent>, 'foo'>
>;
type MockFn<TArguments extends ReadonlyArray<any>, TReturn> = {
  (...args: TArguments): TReturn,
  mock: {
    calls: Array<TArguments>,
  }
};

declare function fn<TArguments extends ReadonlyArray<any>, TReturn>(
  implementation?: (...args: TArguments) => TReturn,
): MockFn<TArguments, TReturn>

const Component = fn<[{user: unknown}], _>(({user}) => (
  <div />
));


let RefetchContainer = HOC<any, _>(Component); // OK, the mock takes the props
<RefetchContainer />; // Error, `user` is missing

// This test makes sure that create element issues always point to callers of the
// component instead of the defintion
const C = require('./C');
const View = require('./View');

const _a = <C component={View}></ C>;
