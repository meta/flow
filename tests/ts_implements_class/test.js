import {Emitter, Good} from 'emitter-like';

new Good().on('x') as Emitter;

class FlowImplementation implements Emitter { // ERROR
  on(name: string): this {
    return this;
  }
}
