import type { PlanWaypointIndicatorIcon, PlanWaypointMotion } from "../state/models";

export const PLANNING_MOTION_TIMEOUT_LIMITS_MS = { min: 100, max: 10_000 } as const;

export const DEFAULT_PLANNING_MOTION_TIMEOUT_MS: Readonly<Record<PlanWaypointIndicatorIcon, number>> = {
  forward: 4000,
  rotate: 2000,
  swing: 2000,
  boomerang: 4000,
};

export function normalizePlanningMotionTimeout(value: unknown): number | undefined {
  if (typeof value !== "number" || !Number.isFinite(value)) return undefined;
  const { min, max } = PLANNING_MOTION_TIMEOUT_LIMITS_MS;
  return Math.min(max, Math.max(min, Math.round(value)));
}

export function planningMotionTimeoutMs(
  motion: Readonly<Pick<PlanWaypointMotion, "type" | "timeoutMs">>,
): number {
  return normalizePlanningMotionTimeout(motion.timeoutMs) ?? DEFAULT_PLANNING_MOTION_TIMEOUT_MS[motion.type];
}

export function usesPlanningMotionTimeout(code: string): boolean {
  return /\$\{timeout\}|(^|[^A-Za-z0-9_])@timeout(?![A-Za-z0-9_])/.test(code);
}
