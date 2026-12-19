# Global Validation Suite

This file defines the mandatory validation suite for this project.

## Validation Commands
The integration task must execute these commands in order. If any command fails (exit code != 0), validation fails.

```bash
# Command to run unit tests
npm run test:unit

# Command to run integration tests
npm run test:integration
```
