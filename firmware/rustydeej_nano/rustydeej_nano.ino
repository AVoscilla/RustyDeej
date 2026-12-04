/*
 * RustyDeej Firmware — Scalable Arduino Controller
 *
 * Compatible with Arduino Nano (including TenstarRobot / CH340 clones),
 * Uno, Pro Mini, Mega, etc.
 *
 * Protocol (115200 baud, newline-terminated):
 *   Host -> Board:  RDEEJ?
 *   Board -> Host:  RDEEJ:HELLO:v1:S=<sliders>:B=<buttons>
 *   Board -> Host:  RDEEJ:D:<s0>|<s1>|...              (when NUM_BUTTONS == 0)
 *                   RDEEJ:D:<s0>|<s1>|...;B:<b0>|<b1>  (when NUM_BUTTONS > 0)
 */

#include <Arduino.h>

// ============================================================================
// USER CONFIGURATION — Edit these to match your wiring
// ============================================================================

// Analog pins connected to your potentiometers / sliders.
// Add or remove pins here to scale to any number of channels.
const uint8_t SLIDER_PINS[] = { A0, A1, A2, A3, A4 };

// Number of physical buttons (wired between pin and GND, using INPUT_PULLUP).
// Set to 0 if you don't have buttons wired.
#define NUM_BUTTONS 0
#if NUM_BUTTONS > 0
const uint8_t BUTTON_PINS[NUM_BUTTONS] = { 2, 3 };
#endif

// Serial baud rate (must match rustydeej-hw default).
const unsigned long BAUD_RATE = 115200;

// Number of ADC samples averaged per slider read (reduces jitter).
const uint8_t ADC_SAMPLES = 4;

// Minimum raw change (0..1023) required to trigger an immediate update.
// Endpoints (0 and 1023) always snap cleanly regardless of deadzone.
const int DEADZONE = 4;

// Periodic full-state heartbeat interval (ms) for disconnect detection & sync.
const unsigned long HEARTBEAT_MS = 500;

// Loop pacing (ms) — 10ms = up to 100 Hz responsiveness.
const unsigned long POLL_INTERVAL_MS = 10;

// ============================================================================
// INTERNALS
// ============================================================================

const uint8_t NUM_SLIDERS = sizeof(SLIDER_PINS) / sizeof(SLIDER_PINS[0]);
const uint8_t PROTOCOL_VERSION = 1;

int lastSentSliders[NUM_SLIDERS];
#if NUM_BUTTONS > 0
uint8_t lastSentButtons[NUM_BUTTONS];
#endif

unsigned long lastSendMs = 0;
char cmdBuf[24];
uint8_t cmdLen = 0;

void sendHello() {
  Serial.print(F("RDEEJ:HELLO:v"));
  Serial.print(PROTOCOL_VERSION);
  Serial.print(F(":S="));
  Serial.print(NUM_SLIDERS);
  Serial.print(F(":B="));
  Serial.println(NUM_BUTTONS);
}

int readSliderAveraged(uint8_t pin) {
  // Dummy read lets the AVR ADC mux settle between high-impedance pots.
  analogRead(pin);
  long sum = 0;
  for (uint8_t i = 0; i < ADC_SAMPLES; i++) {
    sum += analogRead(pin);
  }
  return (int)(sum / ADC_SAMPLES);
}

void sendState(const int* sliders) {
  Serial.print(F("RDEEJ:D:"));
  for (uint8_t i = 0; i < NUM_SLIDERS; i++) {
    if (i > 0) {
      Serial.print('|');
    }
    Serial.print(sliders[i]);
  }

#if NUM_BUTTONS > 0
  Serial.print(F(";B:"));
  for (uint8_t i = 0; i < NUM_BUTTONS; i++) {
    if (i > 0) {
      Serial.print('|');
    }
    Serial.print(lastSentButtons[i]);
  }
#endif

  Serial.println();
  lastSendMs = millis();
}

bool handleSerialCommands() {
  bool forceSend = false;
  while (Serial.available() > 0) {
    char c = (char)Serial.read();
    if (c == '\r') {
      continue;
    }
    if (c == '\n') {
      cmdBuf[cmdLen] = '\0';
      if (strcmp(cmdBuf, "RDEEJ?") == 0) {
        sendHello();
        forceSend = true;
      }
      cmdLen = 0;
    } else if (cmdLen < sizeof(cmdBuf) - 1) {
      cmdBuf[cmdLen++] = c;
    }
  }
  return forceSend;
}

void setup() {
  for (uint8_t i = 0; i < NUM_SLIDERS; i++) {
    pinMode(SLIDER_PINS[i], INPUT);
    lastSentSliders[i] = -100; // Force initial sync
  }

#if NUM_BUTTONS > 0
  for (uint8_t i = 0; i < NUM_BUTTONS; i++) {
    pinMode(BUTTON_PINS[i], INPUT_PULLUP);
    lastSentButtons[i] = 0;
  }
#endif

  Serial.begin(BAUD_RATE);
  delay(50);
  sendHello();
}

void loop() {
  bool dirty = handleSerialCommands();
  int currentSliders[NUM_SLIDERS];

  for (uint8_t i = 0; i < NUM_SLIDERS; i++) {
    int val = readSliderAveraged(SLIDER_PINS[i]);
    // Snap near endpoints so pots reliably hit exact 0 and 1023.
    if (val <= 2) val = 0;
    if (val >= 1021) val = 1023;
    currentSliders[i] = val;

    int diff = abs(val - lastSentSliders[i]);
    bool hitEndpoint = (val == 0 || val == 1023) && (val != lastSentSliders[i]);
    if (diff >= DEADZONE || hitEndpoint) {
      dirty = true;
    }
  }

#if NUM_BUTTONS > 0
  for (uint8_t i = 0; i < NUM_BUTTONS; i++) {
    // Active-low with INPUT_PULLUP: 1 = pressed, 0 = released.
    uint8_t state = (digitalRead(BUTTON_PINS[i]) == LOW) ? 1 : 0;
    if (state != lastSentButtons[i]) {
      lastSentButtons[i] = state;
      dirty = true;
    }
  }
#endif

  unsigned long now = millis();
  if (dirty || (now - lastSendMs >= HEARTBEAT_MS)) {
    for (uint8_t i = 0; i < NUM_SLIDERS; i++) {
      lastSentSliders[i] = currentSliders[i];
    }
    sendState(currentSliders);
  }

  delay(POLL_INTERVAL_MS);
}
