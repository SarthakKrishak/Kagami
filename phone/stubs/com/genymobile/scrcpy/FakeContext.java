package com.genymobile.scrcpy;
/** Stands in for the class of the same name in scrcpy-server, which acts as Android's own shell app. */
public abstract class FakeContext extends android.content.Context { public static FakeContext get() { throw new RuntimeException(); } }
