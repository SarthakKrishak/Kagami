package android.media;
/** Some of these are not part of the public Android SDK, but adb's user may call them (Android 13 or later). */
public class AudioManager {
    public static final int MODE_IN_CALL = 2, MODE_IN_COMMUNICATION = 3;
    public AudioManager(android.content.Context context) { }
    public int getMode() { throw new RuntimeException(); }
    public void setMicrophoneMute(boolean on) { }
    public boolean isPstnCallAudioInterceptable() { throw new RuntimeException(); }
    public AudioRecord getCallDownlinkExtractionAudioRecord(AudioFormat format) { throw new RuntimeException(); }
    public AudioTrack getCallUplinkInjectionAudioTrack(AudioFormat format) { throw new RuntimeException(); }
}
