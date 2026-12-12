-- Keep the user-facing error message with a failed transfer, not only its code.
ALTER TABLE transfers ADD COLUMN error_message TEXT;
