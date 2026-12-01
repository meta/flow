import * as React from 'react';

// An annotation repositions the component it stands for, so the element renders it where it is
// created, as in subtyping.
component FooImpl() {
  return null;
}
const Foo: typeof FooImpl = FooImpl;
component Bar() {
  return null;
}
component Baz() {
  return null;
}
component Takes(icon: renders? (Bar | Baz)) {
  return null;
}
<Takes
  icon={
    // $FlowExpectedError[incompatible-type]
    <Foo />
  }
/>;

// So does an annotation with an instantiation of a generic component, which instantiation
// repositions at the application.
component GenericImpl<T>(value: T) {
  return null;
}
const Generic = GenericImpl as typeof GenericImpl<string>;
<Takes
  icon={
    // $FlowExpectedError[incompatible-type]
    <Generic value="" />
  }
/>;
