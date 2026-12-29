/*
 * @flow
 * @format
 */

import type {SuiteType} from '../Tester';
const {suite, test} = require('../Tester');

module.exports = (suite(({addFile, flowCmd, labels}) => [
  test('--for-tool prints a type destructor evaluated', [
    addFile('destructor.js')
      .flowCmd([
        'dump-types',
        '--for-tool',
        '2',
        '--strip-root',
        'destructor.js',
      ])
      .stdout(
        `
          destructor.js:1:15: {"expression_type":{"def":{"arrtype":{"elem_t":{"destructor":{"kind":"PropertyType","name":"a"},"kind":"Eval","type":{"def":{"kind":"Obj","objtype":{"call_t":null,"flags":{"obj_kind":{"kind":"Exact"}},"props":{"a":{"kind":"Field","optional":false,"polarity":"neutral","type":"<recursion>"}},"proto_t":"<recursion>"}},"kind":"Def","reason":"destructor.js:1:19-24"}},"elements":[{"name":null,"optional":false,"polarity":"neutral","t":{"destructor":{"kind":"PropertyType","name":"a"},"kind":"Eval","type":{"def":{"kind":"Obj","objtype":{"call_t":null,"flags":{"obj_kind":{"kind":"Exact"}},"props":{"a":{"kind":"Field","optional":false,"polarity":"neutral","type":"<recursion>"}},"proto_t":"<recursion>"}},"kind":"Def","reason":"destructor.js:1:19-24"}}}],"inexact":false,"kind":"TupleAT","max_arity":1,"min_arity":1},"kind":"Arr"},"kind":"Def","reason":"destructor.js:1:18-30"}}
          destructor.js:1:15-30: {"expression_type":{"def":{"arrtype":{"elem_t":{"destructor":{"kind":"PropertyType","name":"a"},"kind":"Eval","type":{"def":{"kind":"Obj","objtype":{"call_t":null,"flags":{"obj_kind":{"kind":"Exact"}},"props":{"a":{"kind":"Field","optional":false,"polarity":"neutral","type":"<recursion>"}},"proto_t":"<recursion>"}},"kind":"Def","reason":"destructor.js:1:19-24"}},"elements":[{"name":null,"optional":false,"polarity":"neutral","t":{"destructor":{"kind":"PropertyType","name":"a"},"kind":"Eval","type":{"def":{"kind":"Obj","objtype":{"call_t":null,"flags":{"obj_kind":{"kind":"Exact"}},"props":{"a":{"kind":"Field","optional":false,"polarity":"neutral","type":"<recursion>"}},"proto_t":"<recursion>"}},"kind":"Def","reason":"destructor.js:1:19-24"}}}],"inexact":false,"kind":"TupleAT","max_arity":1,"min_arity":1},"kind":"Arr"},"kind":"Def","reason":"destructor.js:1:18-30"}}
          destructor.js:1:18-30: {"expression_type":{"def":{"arrtype":{"elem_t":{"destructor":{"kind":"PropertyType","name":"a"},"kind":"Eval","type":{"def":{"kind":"Obj","objtype":{"call_t":null,"flags":{"obj_kind":{"kind":"Exact"}},"props":{"a":{"kind":"Field","optional":false,"polarity":"neutral","type":"<recursion>"}},"proto_t":"<recursion>"}},"kind":"Def","reason":"destructor.js:1:19-24"}},"elements":[{"name":null,"optional":false,"polarity":"neutral","t":{"destructor":{"kind":"PropertyType","name":"a"},"kind":"Eval","type":{"def":{"kind":"Obj","objtype":{"call_t":null,"flags":{"obj_kind":{"kind":"Exact"}},"props":{"a":{"kind":"Field","optional":false,"polarity":"neutral","type":"<recursion>"}},"proto_t":"<recursion>"}},"kind":"Def","reason":"destructor.js:1:19-24"}}}],"inexact":false,"kind":"TupleAT","max_arity":1,"min_arity":1},"kind":"Arr"},"kind":"Def","reason":"destructor.js:1:18-30"}}
          destructor.js:1:19-24: {"expression_type":{"def":{"kind":"Obj","objtype":{"call_t":null,"flags":{"obj_kind":{"kind":"Exact"}},"props":{"a":{"kind":"Field","optional":false,"polarity":"neutral","type":{"def":{"from_annot":true,"kind":"SingletonNum","number":1,"string":"1"},"kind":"Def","reason":"destructor.js:1:23"}}},"proto_t":{"kind":"ObjProto"}}},"kind":"Def","reason":"destructor.js:1:19-24"}}
          destructor.js:1:19-29: {"expression_type":{"def":{"from_annot":true,"kind":"SingletonNum","number":1,"string":"1"},"kind":"Def","reason":"destructor.js:1:23"}}
          destructor.js:1:20: {"expression_type":{"def":{"from_annot":true,"kind":"SingletonNum","number":1,"string":"1"},"kind":"Def","reason":"destructor.js:1:23"}}
          destructor.js:1:23: {"expression_type":{"def":{"from_annot":true,"kind":"SingletonNum","number":1,"string":"1"},"kind":"Def","reason":"destructor.js:1:23"}}
          destructor.js:1:26-28: {"expression_type":{"def":{"from_annot":true,"kind":"SingletonStr","value":"a"},"kind":"Def","reason":"destructor.js:1:26-28"}}

        `,
      )
      .exitCodes([0]),
    flowCmd([
      'dump-types',
      '--for-tool',
      '2',
      '--evaluate-type-destructors',
      '--strip-root',
      'destructor.js',
    ])
      .stdout(
        `
          destructor.js:1:15: {"expression_type":{"def":{"arrtype":{"elem_t":{"def":{"from_annot":true,"kind":"SingletonNum","number":1,"string":"1"},"kind":"Def","reason":"destructor.js:1:23"},"elements":[{"name":null,"optional":false,"polarity":"neutral","t":{"def":{"from_annot":true,"kind":"SingletonNum","number":1,"string":"1"},"kind":"Def","reason":"destructor.js:1:23"}}],"inexact":false,"kind":"TupleAT","max_arity":1,"min_arity":1},"kind":"Arr"},"kind":"Def","reason":"destructor.js:1:18-30"}}
          destructor.js:1:15-30: {"expression_type":{"def":{"arrtype":{"elem_t":{"def":{"from_annot":true,"kind":"SingletonNum","number":1,"string":"1"},"kind":"Def","reason":"destructor.js:1:23"},"elements":[{"name":null,"optional":false,"polarity":"neutral","t":{"def":{"from_annot":true,"kind":"SingletonNum","number":1,"string":"1"},"kind":"Def","reason":"destructor.js:1:23"}}],"inexact":false,"kind":"TupleAT","max_arity":1,"min_arity":1},"kind":"Arr"},"kind":"Def","reason":"destructor.js:1:18-30"}}
          destructor.js:1:18-30: {"expression_type":{"def":{"arrtype":{"elem_t":{"def":{"from_annot":true,"kind":"SingletonNum","number":1,"string":"1"},"kind":"Def","reason":"destructor.js:1:23"},"elements":[{"name":null,"optional":false,"polarity":"neutral","t":{"def":{"from_annot":true,"kind":"SingletonNum","number":1,"string":"1"},"kind":"Def","reason":"destructor.js:1:23"}}],"inexact":false,"kind":"TupleAT","max_arity":1,"min_arity":1},"kind":"Arr"},"kind":"Def","reason":"destructor.js:1:18-30"}}
          destructor.js:1:19-24: {"expression_type":{"def":{"kind":"Obj","objtype":{"call_t":null,"flags":{"obj_kind":{"kind":"Exact"}},"props":{"a":{"kind":"Field","optional":false,"polarity":"neutral","type":{"def":{"from_annot":true,"kind":"SingletonNum","number":1,"string":"1"},"kind":"Def","reason":"destructor.js:1:23"}}},"proto_t":{"kind":"ObjProto"}}},"kind":"Def","reason":"destructor.js:1:19-24"}}
          destructor.js:1:19-29: {"expression_type":{"def":{"from_annot":true,"kind":"SingletonNum","number":1,"string":"1"},"kind":"Def","reason":"destructor.js:1:23"}}
          destructor.js:1:20: {"expression_type":{"def":{"from_annot":true,"kind":"SingletonNum","number":1,"string":"1"},"kind":"Def","reason":"destructor.js:1:23"}}
          destructor.js:1:23: {"expression_type":{"def":{"from_annot":true,"kind":"SingletonNum","number":1,"string":"1"},"kind":"Def","reason":"destructor.js:1:23"}}
          destructor.js:1:26-28: {"expression_type":{"def":{"from_annot":true,"kind":"SingletonStr","value":"a"},"kind":"Def","reason":"destructor.js:1:26-28"}}

        `,
      )
      .exitCodes([0]),
  ]),
  // Evaluating a destructor of a type parameter leaves a placeholder, which prints as the destructor.
  test('--for-tool prints a destructor stuck on a type parameter as itself', [
    addFile('stuck.js')
      .flowCmd(['dump-types', '--for-tool', '2', '--strip-root', 'stuck.js'])
      .stdout(labels.write('stuck.js'))
      .exitCodes([0]),
    flowCmd([
      'dump-types',
      '--for-tool',
      '2',
      '--evaluate-type-destructors',
      '--strip-root',
      'stuck.js',
    ])
      .stdout(labels.read('stuck.js'))
      .exitCodes([0]),
  ]),
  test('--for-tool leaves $ReactDeepReadOnly unevaluated', [
    addFile('dro.js')
      .flowCmd(['dump-types', '--for-tool', '2', '--strip-root', 'dro.js'])
      .stdout(labels.write('dro.js'))
      .exitCodes([0]),
    flowCmd([
      'dump-types',
      '--for-tool',
      '2',
      '--evaluate-type-destructors',
      '--strip-root',
      'dro.js',
    ])
      .stdout(labels.read('dro.js'))
      .exitCodes([0]),
  ]),
]): SuiteType);
