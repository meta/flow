/*
 * @flow
 */

import type {SuiteType} from "../Tester";
const {suite, test} = require('../Tester');

module.exports = (suite(({addFile, removeFile, flowCmd}) => [
  test('node - Adding a package.json should NOT kill the server', [
    addFile('start.json', 'package.json')
      .startFlowServer()
      .flowCmd(['status', '--no-auto-start'], undefined, false)
      .exitCodes([0])
      .verifyServerStatus('running'),
  ]).flowConfig('node_flowconfig').noAutoRestart(),
  test('haste - Adding a package.json should NOT kill the server', [
    addFile('start.json', 'package.json')
      .startFlowServer()
      .flowCmd(['status', '--no-auto-start'], undefined, false)
      .exitCodes([0])
      .verifyServerStatus('running'),
  ]).flowConfig('haste_flowconfig').noAutoRestart(),

  test('node - Removing a package.json should NOT kill the server', [
    addFile('start.json', 'package.json'),
    removeFile('package.json')
      .startFlowServer()
      .flowCmd(['status', '--no-auto-start'], undefined, false)
      .exitCodes([0])
      .verifyServerStatus('running'),
  ]).flowConfig('node_flowconfig').noAutoRestart(),
  test('haste - Removing a package.json should NOT kill the server', [
    addFile('start.json', 'package.json'),
    removeFile('package.json')
      .startFlowServer()
      .flowCmd(['status', '--no-auto-start'], undefined, false)
      .exitCodes([0])
      .verifyServerStatus('running'),
  ]).flowConfig('haste_flowconfig').noAutoRestart(),

  test('node - Changing the name field should NOT kill the server', [
    addFile('start.json', 'package.json'),
    addFile('nameChange.json', 'package.json')
      .startFlowServer()
      .flowCmd(['status', '--no-auto-start'], undefined, false)
      .exitCodes([0])
      .verifyServerStatus('running'),
  ]).flowConfig('node_flowconfig').noAutoRestart(),
  test('haste - Changing the name field should NOT kill the server', [
    addFile('start.json', 'package.json'),
    addFile('nameChange.json', 'package.json')
      .startFlowServer()
      .flowCmd(['status', '--no-auto-start'], undefined, false)
      .exitCodes([0])
      .verifyServerStatus('running'),
  ]).flowConfig('haste_flowconfig').noAutoRestart(),

  test('node - Changing the main field should NOT kill the server', [
    addFile('start.json', 'package.json'),
    addFile('mainChange.json', 'package.json')
      .startFlowServer()
      .flowCmd(['status', '--no-auto-start'], undefined, false)
      .exitCodes([0])
      .verifyServerStatus('running'),
  ]).flowConfig('node_flowconfig').noAutoRestart(),
  test('haste - Changing the main field should NOT kill the server', [
    addFile('start.json', 'package.json'),
    addFile('mainChange.json', 'package.json')
      .startFlowServer()
      .flowCmd(['status', '--no-auto-start'], undefined, false)
      .exitCodes([0])
      .verifyServerStatus('running'),
  ]).flowConfig('haste_flowconfig').noAutoRestart(),

  test('node - Changing an irrelevant field should NOT kill the server', [
    addFile('start.json', 'package.json'),
    addFile('irrelevantChange.json', 'package.json')
      .startFlowServer() // makes this step start Flow before irrelevantChange is added
      .flowCmd(['status', '--no-auto-start'], undefined, false)
      .exitCodes([0])
      .verifyServerStatus('running'),
  ]).flowConfig('node_flowconfig').noAutoRestart(),
  test('haste - Changing an irrelevant field should NOT kill the server', [
    addFile('start.json', 'package.json'),
    addFile('irrelevantChange.json', 'package.json')
      .startFlowServer() // makes this step start Flow before irrelevantChange is added
      .flowCmd(['status', '--no-auto-start'], undefined, false)
      .exitCodes([0])
      .verifyServerStatus('running'),
  ]).flowConfig('haste_flowconfig').noAutoRestart(),

  test('node - Making package invalid should NOT kill the server', [
    addFile('start.json', 'package.json'),
    addFile('invalidPackage.json', 'package.json')
      .startFlowServer()
      .flowCmd(['status', '--no-auto-start'], undefined, false)
      .exitCodes([2])
      .verifyServerStatus('running'),
  ]).flowConfig('node_flowconfig').noAutoRestart(),
  test('haste - Making package invalid should NOT kill the server', [
    addFile('start.json', 'package.json'),
    addFile('invalidPackage.json', 'package.json')
      .startFlowServer()
      .flowCmd(['status', '--no-auto-start'], undefined, false)
      .exitCodes([2])
      .verifyServerStatus('running'),
  ]).flowConfig('haste_flowconfig').noAutoRestart(),

  test('node - Changes to an invalid package should NOT kill the server', [
    addFile('invalidPackage.json', 'package.json'),
    addFile('invalidPackage2.json', 'package.json')
      .startFlowServer() // makes this step start Flow before invalidPackage2 is added
      .flowCmd(['status', '--no-auto-start'], undefined, false)
      .exitCodes([2])
      .verifyServerStatus('running'),
  ]).flowConfig('node_flowconfig').noAutoRestart(),
  test('haste - Changes to an invalid package should NOT kill the server', [
    addFile('invalidPackage.json', 'package.json')
      .startFlowServer() // makes this step start Flow before invalidPackage2 is added
      .flowCmd(['status', '--no-auto-start'], undefined, false)
      .exitCodes([2])
      .verifyServerStatus('running'),
    addFile('invalidPackage2.json', 'package.json')
      .flowCmd(['status', '--no-auto-start'], undefined, false)
      .exitCodes([2])
      .verifyServerStatus('running'),
  ]).flowConfig('haste_flowconfig').noAutoRestart(),

  test('node - When using main_fields, a change which resolves to '+
    'the same main file should NOT kill the server', [
    addFile('start.json', 'package.json'),
    addFile('irrelevantChangeMainField.json', 'package.json')
      .startFlowServer()
      .flowCmd(['status', '--no-auto-start'], undefined, false)
      .exitCodes([0])
      .verifyServerStatus('running')
  ]).flowConfig('node_flowconfig_with_main_field').noAutoRestart(),

  test('node - Changing the exports field should NOT kill the server', [
    addFile('start.json', 'package.json'),
    addFile('exportsChangeShorthand.json', 'package.json')
      .startFlowServer()
      .flowCmd(['status', '--no-auto-start'], undefined, false)
      .exitCodes([0])
      .verifyServerStatus('running'),
  ]).flowConfig('node_flowconfig').noAutoRestart(),

  test('node - Changing the exports field between equivalent shorthand and longhand values should NOT kill the server', [
    addFile('exportsChangeShorthand.json', 'package.json'),
    addFile('exportsChangeLonghand.json', 'package.json')
      .startFlowServer()
      .flowCmd(['status', '--no-auto-start'], undefined, false)
      .exitCodes([0])
      .verifyServerStatus('running'),
  ]).flowConfig('node_flowconfig').noAutoRestart(),
]) as SuiteType);
