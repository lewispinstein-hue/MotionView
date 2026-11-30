import assert from "node:assert/strict";

export async function runPlanningTimeoutTests(server) {
  const { PlanningFeature } = await server.ssrLoadModule("/planning/PlanningFeature.ts");
  const { PlanningMotionSelection } = await server.ssrLoadModule("/planning/planningMotionSelection.ts");
  const { normalizeWaypointMotions } = await server.ssrLoadModule("/planning/planningMotions.ts");
  const { generatePlanningCode } = await server.ssrLoadModule("/planning/planningCode.ts");
  const { MotionViewDocumentSerializer } = await server.ssrLoadModule("/app/persistence/MotionViewDocumentSerializer.ts");
  const { createPlanningTemplateConfiguration, normalizePlanningTemplateConfiguration } =
    await server.ssrLoadModule("/planning/planningTemplatePresets.ts");
  const { DEFAULT_PLANNING_MOTION_TIMEOUT_MS: defaults, normalizePlanningMotionTimeout } =
    await server.ssrLoadModule("/planning/planningMotionTimeouts.ts");
  const configuration = { ...createPlanningTemplateConfiguration(), library: "lemlib" };
  const templates = configuration.templates.lemlib;

  for (const [value, expected] of [[1, 100], [99999, 10000], [1200.7, 1201],
    [NaN, undefined], [Infinity, undefined], [null, undefined], ["1500", undefined]]) {
    assert.equal(normalizePlanningMotionTimeout(value), expected);
    const normalized = normalizeWaypointMotions([{ id: "motion", type: "forward", timeoutMs: value }]);
    assert.equal(normalized[0].timeoutMs, expected);
    assert.equal(Object.hasOwn(normalized[0], "timeoutMs"), expected !== undefined);
  }

  const original = [
    { id: "drive", type: "forward", timeoutMs: 3500 },
    { id: "turn", type: "rotate", timeoutMs: 1700 },
  ];
  const draft = new PlanningMotionSelection(original, templates, "lemlib");
  draft.setTimeout("drive", 4500);
  draft.swap();
  assert.deepEqual(draft.result.map(({ id, timeoutMs }) => [id, timeoutMs]),
    [["turn", 1700], ["drive", 4500]], "swapping keeps timeouts on their motions");
  draft.toggle("rotate");
  draft.toggle("rotate");
  assert.equal(draft.result[1].timeoutMs, 1700, "reselecting restores the timeout draft");
  assert.deepEqual(new PlanningMotionSelection(original, templates, "lemlib").result, original,
    "discarding an edit leaves the original timeouts intact");
  draft.setTimeout("turn", undefined);
  assert.equal(Object.hasOwn(draft.result[1], "timeoutMs"), false,
    "clearing a timeout restores the motion default");

  const planning = new PlanningFeature();
  planning.setTemplateConfiguration(configuration);
  planning.route.replace([{ x: 0, y: 0, theta: 0, speed: 80 }, { x: 12, y: 24, theta: 90 }]);
  planning.route.updateMotions(0, original);
  const code = generatePlanningCode(planning);
  assert.equal(code,
    "chassis.moveToPoint(12, 24, 3500, {.forwards = true, .maxSpeed = 80, .minSpeed = 0}, false);\n" +
    "chassis.turnToHeading(90, 1700, {.maxSpeed = 80, .minSpeed = 0}, false);");
  planning.route.updateMotions(0, [...original].reverse());
  assert.equal(generatePlanningCode(planning), code.split("\n").reverse().join("\n"));
  assert.equal(planning.history.undo(), true);
  assert.equal(generatePlanningCode(planning), code);

  const firstPath = planning.paths.activeId;
  const otherPath = planning.paths.add();
  planning.paths.select(firstPath);
  planning.route.updateMotions(0, [{ ...original[0], timeoutMs: 4700 }, original[1]]);
  planning.paths.select(otherPath);
  assert.equal(planning.history.undo(), true);
  assert.equal(planning.paths.activeId, firstPath, "undo finds the path containing the timeout edit");
  assert.equal(planning.route.waypoints[0].motions[0].timeoutMs, 3500);
  assert.equal(planning.history.redo(), true);
  assert.equal(planning.route.waypoints[0].motions[0].timeoutMs, 4700);
  planning.paths.derive(firstPath);
  assert.equal(planning.route.waypoints[0].motions[0].timeoutMs, 4700);
  const serializer = new MotionViewDocumentSerializer({
    planning, viewing: { data: { poses: [], watches: [], logs: [], waypoints: [] } }, version: "test",
  });
  for (const document of [JSON.parse(serializer.savedPaths()), serializer.exportPayload("planning", "Timeouts", {})]) {
    const restored = new PlanningFeature();
    restored.load(document);
    assert.deepEqual(restored.paths.items, planning.paths.items,
      "all paths retain timeout values in restart and file round trips");
    assert.equal(generatePlanningCode(restored), generatePlanningCode(planning));
  }

  // Legacy waypoints and existing presets keep their original default durations.
  planning.route.replace([{ x: 0, y: 0 }, { x: 0, y: 12, theta: 90 }]);
  assert.ok(generatePlanningCode(planning).includes("moveToPoint(0, 12, 4000,"));
  for (const type of ["forward", "rotate", "swing", "boomerang"]) {
    planning.route.updateMotions(0, [{ id: type, type }]);
    assert.ok(generatePlanningCode(planning).includes(`, ${defaults[type]},`));
    planning.route.updateMotions(0, [{ id: type, type, timeoutMs: 1234,
      overrideCode: "motion(@timeout,${timeout},@x,@th); raw(789); @timeoutExtra ${unknown} user@timeout" }]);
    assert.equal(generatePlanningCode(planning),
      "motion(1234,1234,0,90); raw(789); @timeoutExtra ${unknown} user@timeout",
      "both forms expand in overrides without rewriting literal code or longer tokens");
    planning.route.updateMotions(0, [{ id: type, type, timeoutMs: 1234, overrideCode: "" }]);
    assert.equal(generatePlanningCode(planning), "", "an empty override remains empty");
  }
  const previous = structuredClone(configuration);
  for (const type of Object.keys(defaults))
    previous.templates.lemlib[type] = templates[type].replace("@timeout", String(defaults[type]));
  assert.equal(normalizePlanningTemplateConfiguration(previous).library, "lemlib",
    "former fixed-timeout presets remain linked to LemLib when restored");

  const custom = createPlanningTemplateConfiguration();
  custom.customLanguage = "python";
  custom.templates.custom.forward = "drive(@timeout)";
  custom.templates.custom.rotate = "turn(${timeout})";
  planning.setTemplateConfiguration(custom);
  planning.route.updateMotions(0, original);
  assert.equal(generatePlanningCode(planning), "    drive(3500)\n    turn(1700)");

  const { simulatePlanningRoute } = await server.ssrLoadModule("/planning/planningSimulation.ts");
  const { normalizePlanningSimulationConfiguration } =
    await server.ssrLoadModule("/planning/planningSimulationConfiguration.ts");
  const request = {
    templateLibrary: "lemlib",
    configuration: normalizePlanningSimulationConfiguration({ library: "lemlib" }),
    waypoints: [{ x: 0, y: 0, theta: 0, speed: 35,
      motions: [{ id: "slow", type: "forward" }] }, { x: 0, y: 120, theta: 0 }],
  };
  const baseline = simulatePlanningRoute(request);
  const changed = structuredClone(request);
  changed.waypoints[0].motions[0].timeoutMs = 100;
  const short = simulatePlanningRoute(changed, baseline);
  assert.equal(short.sections[0].motions[0].outcome, "missed");
  assert.ok(Math.abs(short.sections[0].motions[0].endTime - .1) < 1e-8);
  assert.notEqual(short.sections[0].key, baseline.sections[0].key,
    "editing a timeout invalidates the simulated route suffix");
  changed.waypoints[0].motions[0].overrideCode = "move(@timeout);";
  assert.equal(simulatePlanningRoute(changed).duration, short.duration,
    "placeholder-based motion overrides use the saved timeout in the preview");
  const customRequest = { ...request, templateLibrary: "custom", motionTemplates: templates };
  assert.equal(simulatePlanningRoute(customRequest).duration, baseline.duration,
    "a Custom template using @timeout shares the default timeout with export");
  const noTimeoutTemplates = { ...templates, forward: "moveWithoutTimeout(@x, @y);" };
  assert.notEqual(simulatePlanningRoute({ ...customRequest, motionTemplates: noTimeoutTemplates }, baseline).sections[0].key,
    baseline.sections[0].key, "removing the placeholder invalidates the cached timeout");
  assert.equal(simulatePlanningRoute({ ...customRequest, waypoints: changed.waypoints }).duration, short.duration);
  for (const library of ["ez-template", "jar-template", "vexcode"]) {
    const model = normalizePlanningSimulationConfiguration({ library });
    assert.deepEqual(simulatePlanningRoute({ ...changed, templateLibrary: "custom", configuration: model }).sections[0].samples,
      simulatePlanningRoute({ ...request, templateLibrary: "custom", configuration: model }).sections[0].samples,
      `${library} keeps its existing timeout behavior`);
  }
}
