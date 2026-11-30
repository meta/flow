import * as React from 'react';
import {ViewTransition, addTransitionType, cache, cacheSignal} from 'react';
import type {CacheSignal, ViewTransitionClassPerType, ViewTransitionInstance, ViewTransitionProps} from 'react';

const classes: ViewTransitionClassPerType = {default: 'none', navigation: 'slide'};
const props: ViewTransitionProps = {default: classes, name: 'navigation'};
ViewTransition(props) as React.Node;
<ViewTransition default={classes} name="navigation" />;
<ViewTransition enter={{navigation: 'slide'}} />; // ERROR: `default` is required
<React.ViewTransition exit={42} />; // ERROR: invalid class

const ref: {current: ViewTransitionInstance | null} = {current: null};
<React.ViewTransition ref={ref} />;
<ViewTransition ref={React.createRef<ViewTransitionInstance>()} />;
<ViewTransition ref={instance => {
  if (instance != null) {
    instance.name as string;
    return () => {};
  }
}} />;
<ViewTransition ref={instance => () => 42} />; // ERROR: invalid cleanup return
ViewTransition.$$typeof as symbol;
ViewTransition({}) as React.Node;

addTransitionType('navigation');
React.addTransitionType('navigation');
addTransitionType(42); // ERROR

const lookup = cache((key: string) => key.length);
lookup('alpha') as number;
lookup(42); // ERROR
cache(42); // ERROR
React.cache((key: string) => key.length)('beta') as number;
cacheSignal() as CacheSignal | null;
React.cacheSignal() as React.CacheSignal | null;
