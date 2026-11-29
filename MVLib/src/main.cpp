#include "main.h"
#include "mvlib/types.hpp"

#define MVLIB_USE_SIMPLES
#include "mvlib/api.hpp"
#include "mvlib/Optional/customOdom.hpp"

// Creating motors and controller
pros::Controller master(pros::E_CONTROLLER_MASTER);

pros::MotorGroup left_mg({1, -2, 3},
                pros::MotorGearset::blue,
                pros::v5::MotorUnits::degrees); // Creates a motor group with forwards ports 1 & 3 and reversed port 2

pros::MotorGroup right_mg({-4, 5, -6},
                pros::MotorGearset::blue,
                pros::v5::MotorUnits::degrees); // Creates a motor group with forwards port 5 and reversed ports 4 & 6

// Mock objects for autonomous
pros::MotorGroup intakeMotors({});
pros::adi::Pneumatics stopperPiston(-1, 'A');
typedef struct Parameters {float maxSpeed{}; bool forwards{};} Parameters;
void moveToPoint(float, float, float, Parameters) {} // Function outline: mock PID
void turnToHeading(float, float, Parameters) {} // Function outline: mock PID

/**
 * Runs initialization code. This occurs as soon as the program is started.
 *
 * All other competition modes are blocked by initialize; it is recommended
 * to keep execution time for this mode under a few seconds.
 */
void initialize() {
  pros::lcd::initialize();
  pros::lcd::set_text(1, "Hello PROS User!");

  auto& logger = mvlib::Logger::getInstance(); // Get the logger object

  // Mock odom setup. Replace with your real odom system.
  mvlib::setOdom([]() -> std::optional<mvlib::Pose> {
    return mvlib::Pose{0, 0, 0};
  });

  // Attach our left and right drivetrain MotorGroups to it
  logger.setRobot({
    .leftDrivetrain = &left_mg,
    .rightDrivetrain = &right_mg
  });

  // Set the default smart watches for motor temps, battery voltage, etc
  logger.setDefaultWatches({});

  // Make the SD card log to /usd/logs/MVLib_test.log
  logger.setLoggingLocation("/logs/MVLib_test.log");

  mvlib::WaypointHandle leftGoalWP =
    logger.addWaypoint("Left Goal", {
      .tarX = 10,  // Target 10 x
      .tarY = 8,   // 8 y
      .tarT = 180, // And 180 degrees heading
      .timeoutMs = 15_mvS, // Timeout after 15 seconds
      .linearTol = 1.5, // Consider reached if within 1.5 units
      .thetaTol = 8 // Consider reached if within 8 degrees
    });

  // Store and print the offset
  auto off = leftGoalWP.getOffset();
  logger.info("Left Goal Distance: %.1f, %.1f\n", off.totalOffset, off.offT.value_or(0));

  // Start main telemetry stream
  logger.start();
  logger.info("Finished initialization!");

  logger.watch("ASD", LogLevel::INFO, WatchMode::onChange, 1000_mvMs,
  []() { return 1; },
  LevelOverride<int>{});
}

/**
 * Runs while the robot is in the disabled state of Field Management System or
 * the VEX Competition Switch, following either autonomous or opcontrol. When
 * the robot is enabled, this task will exit.
 */
void disabled() {
  auto& logger = mvlib::Logger::getInstance();
  logger.info("Disabled!");
}

/**
 * Runs after initialize(), and before autonomous when connected to the Field
 * Management System or the VEX Competition Switch. This is intended for
 * competition-specific initialization routines, such as an autonomous selector
 * on the LCD.
 *
 * This task will exit when the robot is enabled and autonomous or opcontrol
 * starts.
 */
void competition_initialize() {
  auto& logger = mvlib::Logger::getInstance();
  logger.info("Competition Initialize!");
}

/**
 * Runs the user autonomous code. This function will be started in its own task
 * with the default priority and stack size whenever the robot is enabled via
 * the Field Management System or the VEX Competition Switch in the autonomous
 * mode. Alternatively, this function may be called in initialize or opcontrol
 * for non-competition testing purposes.
 *
 * If the robot is disabled or communications is lost, the autonomous task
 * will be stopped. Re-enabling the robot will restart the task, not re-start it
 * from where it left off.
 */
void autonomous() {
  auto& logger = mvlib::Logger::getInstance();
  logger.info("Starting autonomous!");
  uint32_t startTime = pros::millis();

  // MotionView generated autonomous code
  stopperPiston.set_value(false);
  moveToPoint(21, 14.2, 4000, {.maxSpeed = 127, .forwards = true});
  turnToHeading(0, 1000, {.maxSpeed = 127});
  moveToPoint(23.8, 28, 4000, {.maxSpeed = 30, .forwards = true});
  turnToHeading(30, 1000, {.maxSpeed = 30});
  intakeMotors.move(127);
  moveToPoint(43.8, 46, 4000, {.maxSpeed = 127, .forwards = true});
  turnToHeading(90, 1000, {.maxSpeed = 127});
  intakeMotors.move(0);
  moveToPoint(66, 46, 4000, {.maxSpeed = 90, .forwards = true});
  turnToHeading(90, 1000, {.maxSpeed = 90});
  moveToPoint(24, 47, 4000, {.maxSpeed = 127, .forwards = false});
  intakeMotors.move(127);
  pros::delay(5000);
  intakeMotors.move(0);
  moveToPoint(56.5, 40.9, 4000, {.maxSpeed = 127, .forwards = true});
  stopperPiston.set_value(true);
  intakeMotors.move(127);
  pros::delay(3000);
  intakeMotors.move(0);
  moveToPoint(62, -1, 4000, {.maxSpeed = 127, .forwards = true});

  logger.info("Finished autonomous! Time: %d ms", pros::millis() - startTime);
}

/**
 * Runs the operator control code. This function will be started in its own task
 * with the default priority and stack size whenever the robot is enabled via
 * the Field Management System or the VEX Competition Switch in the operator
 * control mode.
 *
 * If no competition control is connected, this function will run immediately
 * following initialize().
 *
 * If the robot is disabled or communications is lost, the
 * operator control task will be stopped. Re-enabling the robot will restart the
 * task, not resume it from where it left off.
 */
void opcontrol() {
  auto& logger = mvlib::Logger::getInstance();
  logger.info("Starting opcontrol!");

  mvlib::WatchHandle joystickWatch =
    logger.watch("Joystick Right X", LogLevel::INFO, WatchMode::onInterval, 100_mvMs,
    []() { return master.get_analog(ANALOG_RIGHT_X); });

  joystickWatch.resyncRoster(); // Make sure roster is synced to MotionView

  while (true) {
    // Arcade control scheme
    int dir = master.get_analog(ANALOG_LEFT_Y);    // Gets amount forward/backward from left joystick
    int turn = master.get_analog(ANALOG_RIGHT_X);  // Gets the turn left/right from right joystick
    left_mg.move(dir - turn);                      // Sets left motor voltage
    right_mg.move(dir + turn);                     // Sets right motor voltage
    pros::delay(20);                          // Run for 20 ms then update
  }
}
