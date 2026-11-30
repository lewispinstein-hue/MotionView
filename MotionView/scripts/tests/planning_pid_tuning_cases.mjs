import assert from "node:assert/strict";

export async function runPlanningPIDTuningTests(server) {
  const { tunePlanningSimulationPID: tune } = await server.ssrLoadModule("/planning/planningSimulationPIDTuning.ts");
  const { normalizePlanningSimulationConfiguration: normalize, PLANNING_PID_ROLES } =
    await server.ssrLoadModule("/planning/planningSimulationConfiguration.ts");
  const { simulatePlanningRoute: simulate } = await server.ssrLoadModule("/planning/planningSimulation.ts");
  const { PlanningFeature } = await server.ssrLoadModule("/planning/PlanningFeature.ts");
  const { createPlanningTemplateConfiguration } = await server.ssrLoadModule("/planning/planningTemplatePresets.ts");
  const { generatePlanningCode } = await server.ssrLoadModule("/planning/planningCode.ts");
  const { MotionViewDocumentSerializer } = await server.ssrLoadModule("/app/persistence/MotionViewDocumentSerializer.ts");
  const rolesFor = {
    lemlib: ["lateralPID", "angularPID"],
    "ez-template": ["lateralPID", "pointSteeringPID", "boomerangSteeringPID", "turnPID", "swingPID"],
    "jar-template": ["lateralPID", "pointSteeringPID", "turnPID", "swingPID"],
    custom: PLANNING_PID_ROLES,
  };
  const route = (type, changes = {}, target = {}) => [
    { x: 0, y: 0, theta: type === "forward" ? 45 : 0, speed: 127, forwards: true, lead: .6,
      motions: [{ id: type, type }], ...changes },
    { x: 24, y: 24, theta: 90, ...target },
  ];
  const trained = new Map();
  for (const model of Object.keys(rolesFor)) {
    const configuration = normalize({ library: "custom", previewModel: model });
    const original = structuredClone(configuration);
    const gains = tune(configuration);
    assert.deepEqual(configuration, original, "tuning never mutates the supplied settings");
    assert.deepEqual(Object.keys(gains).sort(), [...rolesFor[model]].sort(),
      `${model} updates only the PID rows used by its controller`);
    const tuned = normalize(gains, configuration);
    trained.set(model, tuned);
    for (const [key, value] of Object.entries(tuned)) {
      if (!rolesFor[model].includes(key)) assert.deepEqual(value, original[key],
        `auto-tuning preserves ${key}, including unused PID rows`);
    }
    for (const role of rolesFor[model]) {
      assert.ok(tuned[role].kP > 0 && tuned[role].kP <= 1000);
      assert.equal(tuned[role].kI, 0, "nominal tuning avoids integral windup");
      assert.ok(tuned[role].kD >= 0 && tuned[role].kD <= 1000);
    }
    let beforeError = 0, afterError = 0, beforeTime = 0, afterTime = 0;
    for (const type of ["forward", "rotate", "swing", "boomerang"]) {
      const run = config => simulate({ waypoints: route(type), configuration: config });
      const before = run(configuration), after = run(tuned);
      assert.equal(after.complete, true);
      assert.ok(["reached", "completed"].includes(after.sections[0].outcome), `${model} ${type} finishes`);
      assert.ok(after.sections[0].motions[0].targetError < 1, `${model} ${type} finishes near its target`);
      beforeError += before.sections[0].motions[0].targetError;
      afterError += after.sections[0].motions[0].targetError;
      beforeTime += before.duration; afterTime += after.duration;
    }
    assert.ok(afterError < beforeError, `${model} reduces combined motion error`);
    assert.ok(afterTime < beforeTime, `${model} reduces combined settling time`);

    for (const [type, changes, target] of [
      ["forward", { theta: 0, forwards: false }, { x: 0, y: -30, theta: 0 }],
      ["rotate", { theta: 350 }, { x: 0, y: 0, theta: 10 }],
      ["swing", { motions: [{ id: "left", type: "swing", lockedDriveSide: "left" }] }, {}],
      ["swing", { motions: [{ id: "right", type: "swing", lockedDriveSide: "right" }] }, {}],
    ]) {
      const result = simulate({ waypoints: route(type, changes, target), configuration: tuned });
      assert.ok(result.complete && ["reached", "completed"].includes(result.sections[0].outcome),
        `${model} handles reverse, wraparound, and both Swing sides`);
    }
  }
  assert.deepEqual(tune(normalize({ library: "vexcode" })), {}, "VEXcode has no editable PID controller");

  const nominal = trained.get("lemlib");
  const weak = normalize({ motorWatts: 22, robotWeightPounds: 15, maxSpeedInchesPerSecond: 57.7 });
  const weakTuned = normalize(tune(weak), weak);
  assert.notDeepEqual(weakTuned.lateralPID, nominal.lateralPID, "gains adapt to the simulated drivetrain");
  assert.notDeepEqual(weakTuned.angularPID, nominal.angularPID);
  for (const config of [weakTuned, normalize(tune(normalize({ motorWatts: 88, robotWeightPounds: 25,
    maxSpeedInchesPerSecond: 80, trackWidth: 16 })), normalize({ motorWatts: 88, robotWeightPounds: 25,
    maxSpeedInchesPerSecond: 80, trackWidth: 16 }))]) {
    for (const type of ["forward", "rotate", "swing", "boomerang"]) {
      const result = simulate({ waypoints: route(type), configuration: config });
      assert.ok(result.complete && ["reached", "completed"].includes(result.sections[0].outcome));
    }
  }

  // A single settings edit updates every tuned row, saves it, and undoes as one action.
  const planning = new PlanningFeature();
  planning.setTemplateConfiguration({ ...createPlanningTemplateConfiguration(), library: "lemlib" });
  planning.route.replace(route("boomerang"));
  const firstPath = planning.paths.activeId;
  const otherPath = planning.paths.add(); planning.paths.select(firstPath);
  const beforeConfiguration = structuredClone(planning.simulationConfiguration);
  const beforeCode = generatePlanningCode(planning);
  const beforePaths = structuredClone(planning.paths.items);
  const beforePreview = planning.projection.simulation;
  planning.setSimulationConfiguration(tune(planning.simulationConfiguration));
  const tunedConfiguration = structuredClone(planning.simulationConfiguration);
  assert.notDeepEqual(tunedConfiguration, beforeConfiguration);
  assert.equal(generatePlanningCode(planning), beforeCode, "generated robot code never changes");
  assert.deepEqual(planning.paths.items, beforePaths, "tuning leaves all path data intact");
  assert.notDeepEqual(planning.projection.simulation, beforePreview, "tuning refreshes the simulation");
  planning.paths.select(otherPath);
  assert.equal(planning.history.undo(), true);
  assert.equal(planning.paths.activeId, firstPath);
  assert.deepEqual(planning.simulationConfiguration, beforeConfiguration);
  assert.equal(planning.history.redo(), true);
  assert.deepEqual(planning.simulationConfiguration, tunedConfiguration);
  const serializer = new MotionViewDocumentSerializer({ planning,
    viewing: { data: { poses: [], watches: [], logs: [], waypoints: [] } }, version: "test" });
  for (const document of [JSON.parse(serializer.savedPaths()), serializer.exportPayload("planning", "Tuned", {})]) {
    const restored = new PlanningFeature(); restored.load(document);
    assert.deepEqual(restored.simulationConfiguration, tunedConfiguration);
    assert.deepEqual(restored.paths.items, planning.paths.items);
  }
}
