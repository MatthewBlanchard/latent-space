// Repeated labels in one test denote retries of the original intent.
const created = Date.now().toString(16).padStart(12, "0");
export const testKey = label => created + ":" + label;
