package kagami;

import android.content.Context;
import android.content.pm.ApplicationInfo;
import android.content.pm.PackageManager;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Canvas;
import android.graphics.drawable.Drawable;
import android.media.AudioFormat;
import android.media.AudioManager;
import android.media.AudioRecord;
import android.media.AudioTrack;
import android.media.ThumbnailUtils;
import android.os.Build;
import android.os.Looper;
import android.system.Os;
import android.telecom.TelecomManager;
import android.util.Size;
import com.genymobile.scrcpy.FakeContext;
import com.genymobile.scrcpy.Workarounds;
import java.io.BufferedInputStream;
import java.io.ByteArrayOutputStream;
import java.io.DataInputStream;
import java.io.File;
import java.io.FileDescriptor;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.OutputStream;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * The small part of Kagami that runs on the phone: it tells when there is a phone call, lets the PC take part in it,
 * and makes the little pictures of apps and files. Kagami starts it through adb, and it ends with the connection.
 * Nothing is installed or left behind.
 *
 * Both directions carry messages of the form: type (1 byte), length (4 bytes), content. See src/link.rs.
 */
public final class Helper {
    private static final int IDLE = 0, RINGING = 1, APP_RINGING = 2, ON_CALL = 3, ON_APP_CALL = 4;
    private static final int MAX_MESSAGE = 1 << 20;
    /** What the PC sends, and what it gets. */
    private static final int VOICE_RATE = 16000, CALL_RATE = 48000;
    /** The PC says something at least every 20 seconds. */
    private static final long SILENT_PC = 70000;
    /** While the PC takes part in a call, its sound arrives all the time. */
    private static final long SILENT_VOICE = 3000;
    /** Exists while this program keeps the phone's own microphone quiet. */
    private static final File QUIET = new File("/data/local/tmp/kagami-quiet");
    private static final int ICON = 64, THUMBNAIL = 120;

    private static OutputStream out;
    private static AudioManager audio;
    private static TelecomManager telecom;
    private static PackageManager packages;
    private static final ExecutorService calls = Executors.newSingleThreadExecutor();
    private static final ExecutorService pictures = Executors.newSingleThreadExecutor();
    private static volatile Talk talk;
    private static volatile long lastInput = now(), lastVoice;

    public static void main(String[] args) {
        try {
            // Messages go out through a channel of their own, so that nothing printed can get in between.
            out = new FileOutputStream(Os.dup(FileDescriptor.out));
            Os.dup2(new FileOutputStream("/dev/null").getFD(), 1);
            for (String file : System.getenv("CLASSPATH").split(":")) {
                new File(file).delete();
            }
            Looper.prepareMainLooper();
            Workarounds.apply();
            Context context = FakeContext.get();
            out.write(new byte[] {'K', 'G', 'M', '1'});
            packages = context.getPackageManager();
            try {
                audio = new AudioManager(context);
                telecom = new TelecomManager(context);
            } catch (Throwable t) {
                log("calls", t);
            }
            Runtime.getRuntime().addShutdownHook(new Thread() {
                @Override
                public void run() {
                    Talk t = talk;
                    if (t != null && t.quieted) {
                        quiet(false);
                    }
                }
            });
            if (QUIET.exists()) {
                quiet(false); // an earlier run was cut off
            }
            start("input", new Runnable() {
                @Override
                public void run() {
                    listen();
                }
            });
            start("state", new Runnable() {
                @Override
                public void run() {
                    watch();
                }
            });
            Looper.loop();
        } catch (Throwable t) {
            log("start", t);
        }
        System.exit(1);
    }

    private static void start(String name, Runnable what) {
        new Thread(what, name).start();
    }

    private static long now() {
        return System.nanoTime() / 1000000;
    }

    // ---- Messages ----

    private static void send(int type, byte[] content, int length) {
        byte[] b = new byte[5 + length];
        b[0] = (byte) type;
        put(b, 1, length);
        System.arraycopy(content, 0, b, 5, length);
        try {
            synchronized (out) {
                out.write(b);
            }
        } catch (IOException e) {
            System.exit(0); // the PC is gone
        }
    }

    private static void put(byte[] b, int at, int v) {
        b[at] = (byte) (v >> 24);
        b[at + 1] = (byte) (v >> 16);
        b[at + 2] = (byte) (v >> 8);
        b[at + 3] = (byte) v;
    }

    private static byte[] utf8(String s) {
        return s.getBytes(java.nio.charset.StandardCharsets.UTF_8);
    }

    private static void log(String where, Throwable t) {
        byte[] b = utf8(where + ": " + t);
        send('L', b, b.length);
    }

    private static void listen() {
        DataInputStream in = new DataInputStream(new BufferedInputStream(new FileInputStream(FileDescriptor.in)));
        try {
            while (true) {
                int type = in.readUnsignedByte();
                int length = in.readInt();
                if (length < 0 || length > MAX_MESSAGE) {
                    break;
                }
                final byte[] content = new byte[length];
                in.readFully(content);
                lastInput = now();
                take(type, content);
            }
        } catch (IOException e) {
            // the PC is gone
        }
        System.exit(0);
    }

    private static void take(final int type, final byte[] content) {
        switch (type) {
            case 'V':
                lastVoice = lastInput;
                Talk t = talk;
                if (t != null) {
                    // What doesn't fit is dropped: late sound is worse than none.
                    t.to.write(content, 0, content.length, AudioTrack.WRITE_NON_BLOCKING);
                }
                break;
            case 'T':
            case 'A':
            case 'H':
                calls.execute(new Runnable() {
                    @Override
                    public void run() {
                        if (type == 'A') {
                            answer();
                        } else if (type == 'H') {
                            hangUp();
                        } else if (content[0] == 1) {
                            startTalk();
                        } else {
                            endTalk(null);
                        }
                    }
                });
                break;
            case 'I':
            case 'M':
                pictures.execute(new Runnable() {
                    @Override
                    public void run() {
                        if (type == 'I') {
                            describeApp(new String(content, java.nio.charset.StandardCharsets.UTF_8));
                        } else {
                            thumbnail(content);
                        }
                    }
                });
                break;
            default: // only a sign of life
        }
    }

    // ---- Calls ----

    private static void watch() {
        int told = -1, before = IDLE;
        while (true) {
            int state = audio == null || telecom == null ? IDLE : state();
            // Apps also switch to this mode for a moment without a call.
            boolean sure = state != ON_APP_CALL || before == state || told == APP_RINGING;
            before = state;
            if (state != told && sure) {
                told = state;
                send('S', new byte[] {(byte) state, (byte) (canTalk(state) ? 1 : 0)}, 2);
            }
            if (talk != null && now() - lastVoice > SILENT_VOICE) {
                endTalk(null);
            }
            if (now() - lastInput > SILENT_PC) {
                System.exit(0);
            }
            try {
                Thread.sleep(700);
            } catch (InterruptedException e) {
                return;
            }
        }
    }

    private static int state() {
        try {
            if (telecom.isRinging()) {
                return telecom.isInManagedCall() ? RINGING : APP_RINGING;
            }
        } catch (Throwable t) {
            // asked again in a moment; calls that go on are still noticed below
        }
        int mode = audio.getMode();
        return mode == AudioManager.MODE_IN_CALL ? ON_CALL : mode == AudioManager.MODE_IN_COMMUNICATION ? ON_APP_CALL : IDLE;
    }

    /** Whether this phone lets the PC into its calls at all. */
    private static boolean canTalk(int state) {
        if (state == IDLE || Build.VERSION.SDK_INT < 33) {
            return false;
        }
        try {
            return state == APP_RINGING || state == ON_APP_CALL || audio.isPstnCallAudioInterceptable();
        } catch (Throwable t) {
            log("call sound", t);
            return false;
        }
    }

    private static void answer() {
        try {
            telecom.acceptRingingCall();
        } catch (Throwable t) {
            log("answer", t);
            press(5);
        }
    }

    private static void hangUp() {
        try {
            if (telecom.endCall()) {
                return;
            }
        } catch (Throwable t) {
            log("hang up", t);
        }
        press(6);
    }

    /** The call and end call buttons of a headset or an old phone. */
    private static void press(int key) {
        try {
            Runtime.getRuntime().exec(new String[] {"input", "keyevent", String.valueOf(key)}).waitFor();
        } catch (Exception e) {
            log("key " + key, e);
        }
    }

    private static void quiet(boolean on) {
        try {
            if (on) {
                new FileOutputStream(QUIET).close();
            }
            audio.setMicrophoneMute(on);
            if (!on) {
                QUIET.delete();
            }
        } catch (Throwable t) {
            log("microphone", t);
        }
    }

    private static void startTalk() {
        endTalk(null);
        Throwable problem = null;
        // Right after answering, the call needs a moment to get going.
        for (int i = 0; i < 12; i++) {
            lastVoice = now();
            try {
                Talk t = new Talk();
                talk = t;
                t.start();
                byte[] b = new byte[4];
                put(b, 0, CALL_RATE);
                send('R', b, 4);
                return;
            } catch (Throwable t) {
                problem = t;
            }
            try {
                Thread.sleep(250);
            } catch (InterruptedException e) {
                return;
            }
        }
        log("joining the call", problem);
        send('R', new byte[4], 4);
    }

    /** Ends the PC's part in the call. With `which`, only if that one is still going on. */
    private static void endTalk(Talk which) {
        Talk t;
        synchronized (Helper.class) {
            t = talk;
            if (t == null || which != null && which != t) {
                return;
            }
            talk = null;
        }
        t.close();
        send('R', new byte[4], 4);
    }

    private static final class Talk extends Thread {
        final AudioTrack to;
        final AudioRecord from;
        final boolean quieted;

        Talk() {
            super("talk");
            boolean phoneCall = audio.getMode() == AudioManager.MODE_IN_CALL;
            to = audio.getCallUplinkInjectionAudioTrack(format(VOICE_RATE, AudioFormat.CHANNEL_OUT_MONO));
            AudioRecord record = null;
            try {
                record = audio.getCallDownlinkExtractionAudioRecord(format(CALL_RATE, AudioFormat.CHANNEL_IN_MONO));
                record.startRecording();
                if (record.getRecordingState() != AudioRecord.RECORDSTATE_RECORDING) {
                    throw new IllegalStateException("the phone doesn't share the sound of calls");
                }
                to.play();
            } catch (RuntimeException e) {
                to.release();
                if (record != null) {
                    record.release();
                }
                throw e;
            }
            from = record;
            // In a normal call the phone would mix its own microphone in, so everyone would hear both rooms.
            quieted = phoneCall;
            if (quieted) {
                quiet(true);
            }
        }

        private static AudioFormat format(int rate, int channels) {
            return new AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_16BIT).setSampleRate(rate)
                    .setChannelMask(channels).build();
        }

        @Override
        public void run() {
            byte[] b = new byte[CALL_RATE / 50 * 2]; // 20 ms
            while (talk == this) {
                int n = from.read(b, 0, b.length);
                if (n <= 0) {
                    break; // the call is over
                }
                send('V', b, n);
            }
            endTalk(this);
        }

        void close() {
            if (quieted) {
                quiet(false);
            }
            try {
                from.stop();
                to.pause();
            } catch (IllegalStateException e) {
                // already stopped with the call
            }
            try {
                if (Thread.currentThread() != this) {
                    join(1000);
                }
            } catch (InterruptedException e) {
                // it ends by itself
            }
            from.release();
            to.release();
        }
    }

    // ---- Pictures ----

    /** Answers with: package, 0, name, 0, icon as PNG. */
    private static void describeApp(String name) {
        ByteArrayOutputStream b = new ByteArrayOutputStream();
        try {
            b.write(utf8(name));
            b.write(0);
            ApplicationInfo app = packages.getApplicationInfo(name, 0);
            b.write(utf8(packages.getApplicationLabel(app).toString().replace('\0', ' ')));
            b.write(0);
            Bitmap icon = Bitmap.createBitmap(ICON, ICON, Bitmap.Config.ARGB_8888);
            Drawable d = packages.getApplicationIcon(app);
            d.setBounds(0, 0, ICON, ICON);
            d.draw(new Canvas(icon));
            icon.compress(Bitmap.CompressFormat.PNG, 100, b);
        } catch (Throwable t) {
            log("app", t);
        }
        send('I', b.toByteArray(), b.size());
    }

    /** `asked` is a number and a path. Answers with the number and a small JPEG, or nothing after the number. */
    private static void thumbnail(byte[] asked) {
        ByteArrayOutputStream b = new ByteArrayOutputStream();
        b.write(asked, 0, 4);
        try {
            File file = new File(new String(asked, 4, asked.length - 4, java.nio.charset.StandardCharsets.UTF_8));
            Bitmap picture = Build.VERSION.SDK_INT >= 29 ? picture(file) : smallPicture(file.getPath());
            if (picture != null) {
                ThumbnailUtils.extractThumbnail(picture, THUMBNAIL, THUMBNAIL).compress(Bitmap.CompressFormat.JPEG, 82, b);
            }
        } catch (Throwable t) {
            b.reset(); // no picture: the PC shows a symbol
            b.write(asked, 0, 4);
        }
        send('M', b.toByteArray(), b.size());
    }

    private static Bitmap picture(File file) throws IOException {
        String name = file.getName().toLowerCase(java.util.Locale.ROOT);
        Size size = new Size(THUMBNAIL * 2, THUMBNAIL * 2);
        return name.matches(".*\\.(mp4|mkv|webm|3gp|mov|m4v|ts|avi)")
                ? ThumbnailUtils.createVideoThumbnail(file, size, null)
                : ThumbnailUtils.createImageThumbnail(file, size, null);
    }

    private static Bitmap smallPicture(String path) {
        BitmapFactory.Options o = new BitmapFactory.Options();
        o.inJustDecodeBounds = true;
        BitmapFactory.decodeFile(path, o);
        o.inJustDecodeBounds = false;
        o.inSampleSize = Math.max(1, Math.min(o.outWidth, o.outHeight) / THUMBNAIL);
        return BitmapFactory.decodeFile(path, o);
    }
}
