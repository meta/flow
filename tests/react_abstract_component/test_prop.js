//@flow

function test(x: React.ComponentType<any>) {
  if (x.displayName) {} // We can look for props on components
  if (x.notOnEitherSFCOrClass) {} // Error Not on any component
  if (x.propTypes) {} // Error: propTypes is not on React$AbstractComponentStatics
  x.propTypes = {}; // Error: propTypes is not on React$AbstractComponentStatics
  x.customStatic as empty; // Error: string, merged in from flow-typed/statics.js
}
