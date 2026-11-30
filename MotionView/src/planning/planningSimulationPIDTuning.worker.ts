import { tunePlanningSimulationPID } from "./planningSimulationPIDTuning";
import type { PlanningSimulationConfiguration } from "./planningSimulationConfiguration";

self.onmessage = (event: MessageEvent<PlanningSimulationConfiguration>) => {
  try {
    self.postMessage({ gains: tunePlanningSimulationPID(event.data) });
  } catch {
    self.postMessage({
      error: "PID tuning could not finish. Your settings have not changed.",
    });
  }
};
