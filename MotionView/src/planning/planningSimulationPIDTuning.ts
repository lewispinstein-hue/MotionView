import type { PlanWaypointMotion } from "../state/models";
import { PlanningPreviewDrivetrain } from "./planningPreviewDrivetrain";
import { createPlanningSimulationController } from "./planningSimulationController";
import type { PreviewPose } from "./planningSimulationTypes";
import type {
  PlanningPIDRole,
  PlanningSimulationConfiguration,
  PlanningSimulationConfigurationUpdate,
  PreviewPIDConfiguration,
} from "./planningSimulationConfiguration";

type Gains = Pick<PreviewPIDConfiguration, "kP" | "kI" | "kD">;
type TrialMotion = "forward" | "rotate" | "swing";
const DT = 0.01;
const MAX_TICKS = 800;
const pid = (gains: Gains): PreviewPIDConfiguration => ({
  ...gains,
  windupRange: 0,
  signFlipReset: true,
});

/** Scores the actual controller/plant, including its exit and coast, rather than
 * fitting robot telemetry or changing any of the user's physical assumptions. */
function trialScore(
  config: PlanningSimulationConfiguration,
  type: TrialMotion,
  amount: number,
  speed: number,
): number {
  const angular = type !== "forward";
  const drivetrain = new PlanningPreviewDrivetrain(config);
  let pose: PreviewPose = { x: 0, y: 0, theta: 0 };
  const motion: PlanWaypointMotion = {
    id: "tuning",
    type,
    lockedDriveSide: amount < 0 ? "right" : "left",
  };
  const target = angular
    ? { x: 0, y: 0, theta: (amount * Math.PI) / 180 }
    : { x: 0, y: amount, theta: 0 };
  const controller = createPlanningSimulationController(
    motion,
    target,
    0,
    amount >= 0,
    speed,
    config,
    pose,
    drivetrain,
  );
  const controllerSettles =
    config.previewModel === "lemlib" || config.previewModel === "jar-template";
  const measure = () => (angular ? (pose.theta * 180) / Math.PI : pose.y);
  const advance = (
    left: number,
    right: number,
    heldSide?: "left" | "right",
  ) => {
    const delta = drivetrain.step(left, right, heldSide);
    const mid = pose.theta + delta.turn / 2;
    pose = {
      x: pose.x + Math.sin(mid) * delta.travel,
      y: pose.y + Math.cos(mid) * delta.travel,
      theta: pose.theta + delta.turn,
    };
  };
  let integratedError = 0,
    overshoot = 0,
    dwell = 0,
    finished = false,
    elapsed = 0;
  const scale = Math.abs(amount);
  for (let tick = 0; tick < MAX_TICKS; tick++) {
    const output = controller.update(pose, drivetrain);
    if (![output.left, output.right].every(Number.isFinite)) return Infinity;
    const slow = angular
      ? Math.abs(drivetrain.angularVelocity) < 0.15
      : Math.abs(drivetrain.linearVelocity) < 3;
    dwell = output.arrived && slow ? dwell + 1 : 0;
    finished = controllerSettles ? output.arrived : dwell >= 5;
    advance(
      finished ? 0 : output.left,
      finished ? 0 : output.right,
      finished ? undefined : output.heldSide,
    );
    const error = Math.abs(amount - measure()) / scale;
    integratedError += error * DT;
    overshoot = Math.max(
      overshoot,
      ((measure() - amount) * Math.sign(amount)) / scale,
    );
    elapsed += DT;
    if (finished) break;
  }
  // Settling at speed can leave a large offset once the command releases.
  for (
    let tick = 0;
    tick < 200 &&
    (Math.abs(drivetrain.linearVelocity) > 0.01 ||
      Math.abs(drivetrain.angularVelocity) > 0.001);
    tick++
  ) {
    advance(0, 0);
    overshoot = Math.max(
      overshoot,
      ((measure() - amount) * Math.sign(amount)) / scale,
    );
  }
  const remaining = Math.abs(amount - measure()) / scale;
  return (
    integratedError +
    0.08 * elapsed +
    24 * overshoot +
    12 * remaining +
    (finished ? 0 : 8)
  );
}

/** Bounded, deterministic search. Zero I avoids windup in the nominal model;
 * P/D are chosen for low overshoot with a penalty for slow or unfinished moves. */
function tune(
  configuration: PlanningSimulationConfiguration,
  roles: readonly PlanningPIDRole[],
  types: readonly TrialMotion[],
): Gains {
  const angular = types[0] !== "forward";
  let best: Gains = { kP: angular ? 2 : 10, kI: 0, kD: angular ? 10 : 3 };
  let bestScore = Infinity;
  const seen = new Set<string>();
  const consider = (kP: number, kD: number) => {
    const gains = {
      kP: Math.min(1000, Math.max(0.01, Number(kP.toFixed(4)))),
      kI: 0,
      kD: Math.min(1000, Math.max(0, Number(kD.toFixed(4)))),
    };
    const key = `${gains.kP}:${gains.kD}`;
    if (seen.has(key)) return;
    seen.add(key);
    const config = { ...configuration };
    for (const role of roles) config[role] = pid(gains);
    let score = 0;
    for (const type of types) {
      const amounts = type === "forward" ? [12, 36, -24] : [45, 135, -90];
      for (const [index, amount] of amounts.entries())
        score += trialScore(config, type, amount, [80, 127, 100][index]!);
    }
    if (score < bestScore) {
      bestScore = score;
      best = gains;
    }
  };
  consider(best.kP, best.kD);
  for (const kP of angular ? [0.4, 0.8, 1.6, 3.2, 6.4] : [2, 4, 8, 16, 32])
    for (const kD of angular ? [0, 5, 15, 45, 135] : [0, 10, 30, 80, 180])
      consider(kP, kD);
  for (const factors of [
    [0.65, 1, 1.5],
    [0.85, 1, 1.2],
  ]) {
    const center = best;
    for (const p of factors)
      for (const d of factors) consider(center.kP * p, (center.kD || 1) * d);
  }
  return best;
}

/** Only active PID rows change. Robot/library tuning and generated code stay intact. */
export function tunePlanningSimulationPID(
  configuration: PlanningSimulationConfiguration,
): PlanningSimulationConfigurationUpdate {
  const model = configuration.previewModel;
  if (model === "vexcode") return {};
  const linear = tune(configuration, ["lateralPID"], ["forward"]);
  const config = { ...configuration, lateralPID: pid(linear) };
  if (model === "lemlib") {
    const angular = tune(config, ["angularPID"], ["rotate", "swing"]);
    return { lateralPID: linear, angularPID: angular };
  }
  const angularRoles: PlanningPIDRole[] =
    model === "custom" ? ["angularPID", "turnPID"] : ["turnPID"];
  const turn = tune(config, angularRoles, ["rotate"]);
  const withTurn = {
    ...config,
    angularPID: model === "custom" ? pid(turn) : config.angularPID,
  };
  const swing = tune(withTurn, ["swingPID"], ["swing"]);
  return {
    lateralPID: linear,
    pointSteeringPID: turn,
    turnPID: turn,
    swingPID: swing,
    ...(model === "custom" ? { angularPID: turn } : {}),
    ...(model === "jar-template" ? {} : { boomerangSteeringPID: turn }),
  };
}
