import {OverloadedBoxLikeConstructor, boxOrOther} from './typescript';

// Each polymorphic overload instantiates its parameters, as a single
// polymorphic signature does.
if (boxOrOther instanceof OverloadedBoxLikeConstructor) {
  boxOrOther.value as number;
  boxOrOther.other; // ERROR: the unrelated union member is pruned
}

if (!(boxOrOther instanceof OverloadedBoxLikeConstructor)) {
  boxOrOther.other as string;
  boxOrOther.value; // ERROR: only the unrelated member survives
}
