import * as React from 'react';
import {ViewTransition, cacheSignal} from 'react';
import type {ViewTransitionInstance, ViewTransitionPseudoElement} from 'react';

<ViewTransition onEnter={(instance, types) => {
  instance as ViewTransitionInstance;
  instance.group as ViewTransitionPseudoElement;
  instance.imagePair.getAnimations();
  instance.old.getComputedStyle() as CSSStyleDeclaration;
  const animation = instance.new.animate([{opacity: 0}, {opacity: 1}]);
  types as Array<string>;
  return () => animation.cancel();
}} />;

const signal = cacheSignal();
if (signal != null) {
  signal as AbortSignal;
  signal.aborted as boolean;
}

<React.Fragment ref={(instance) => {
  if (instance != null) {
    instance.blur();
    instance.focus({preventScroll: true});
    instance.focusLast();
    instance.getClientRects() as Array<DOMRect>;
    instance.getRootNode() as Document | ShadowRoot | React.FragmentInstance;
    instance.scrollIntoView(true);
  }
}} />;
