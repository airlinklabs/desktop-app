package dev.airlink.client;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;

import java.net.URI;
import java.net.http.HttpClient;
import java.net.http.HttpRequest;
import java.net.http.HttpResponse;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.time.Duration;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;

/**
 * Speaks with the local bridge of the Airlink desktop app.
 *
 * The bridge is bound to 127.0.0.1 and changes its token on every start. The mod reads the address and
 * the token from bridge.json in the data folder of the app. The panel key never comes here.
 */
public final class BridgeClient {
	private static final HttpClient HTTP = HttpClient.newBuilder()
		.connectTimeout(Duration.ofSeconds(2))
		.version(HttpClient.Version.HTTP_1_1)
		.build();

	private BridgeClient() {
	}

	public record Server(
		String id,
		String shortId,
		String panel,
		String panelName,
		String name,
		String address,
		String status,
		String software,
		String version,
		int players,
		List<String> playerNames,
		String image,
		boolean nodeOnline
	) {
		public boolean running() {
			return "running".equalsIgnoreCase(this.status);
		}
	}

	public record Join(String panel, String server, String name, String address) {
	}

	public record ConsoleLine(long number, String text) {
	}

	private record Config(String url, String token) {
	}

	/** Where the desktop app writes the bridge details. Override with -Dairlink.bridge=... or AIRLINK_BRIDGE. */
	public static Path configPath() {
		String override = System.getProperty("airlink.bridge");
		if (override == null || override.isBlank()) override = System.getenv("AIRLINK_BRIDGE");
		if (override != null && !override.isBlank()) return Path.of(override);
		String home = System.getProperty("user.home", ".");
		String os = System.getProperty("os.name", "").toLowerCase(Locale.ROOT);
		if (os.contains("win")) {
			String appData = System.getenv("APPDATA");
			return Path.of(appData != null && !appData.isBlank() ? appData : home).resolve("dev.airlink.desktop").resolve("bridge.json");
		}
		if (os.contains("mac")) {
			return Path.of(home, "Library", "Application Support", "dev.airlink.desktop", "bridge.json");
		}
		String data = System.getenv("XDG_DATA_HOME");
		Path base = data != null && !data.isBlank() ? Path.of(data) : Path.of(home, ".local", "share");
		return base.resolve("dev.airlink.desktop").resolve("bridge.json");
	}

	private static Config config() throws Exception {
		Path file = configPath();
		if (!Files.isRegularFile(file)) {
			throw new BridgeException("Start the Airlink desktop app and turn on Minecraft there.");
		}
		JsonObject o = JsonParser.parseString(Files.readString(file, StandardCharsets.UTF_8)).getAsJsonObject();
		String url = string(o, "url");
		String token = string(o, "token");
		if (url.isEmpty() || token.isEmpty()) throw new BridgeException("The bridge details of the Airlink app are incomplete.");
		while (url.endsWith("/")) url = url.substring(0, url.length() - 1);
		if (!url.startsWith("http://127.0.0.1:")) throw new BridgeException("The bridge address is not local.");
		return new Config(url, token);
	}

	private static JsonObject request(String method, String path, JsonObject body) throws Exception {
		Config cfg;
		try {
			cfg = config();
		} catch (BridgeException e) {
			throw e;
		} catch (Exception e) {
			throw new BridgeException("The Airlink bridge details could not be read.");
		}
		HttpRequest.Builder b = HttpRequest.newBuilder(URI.create(cfg.url() + path))
			.timeout(Duration.ofSeconds(8))
			.header("Authorization", "Bearer " + cfg.token())
			.header("Accept", "application/json");
		if (body != null) {
			b.header("Content-Type", "application/json");
			b.method(method, HttpRequest.BodyPublishers.ofString(body.toString(), StandardCharsets.UTF_8));
		} else {
			b.method(method, HttpRequest.BodyPublishers.noBody());
		}
		HttpResponse<String> r;
		try {
			r = HTTP.send(b.build(), HttpResponse.BodyHandlers.ofString(StandardCharsets.UTF_8));
		} catch (Exception e) {
			throw new BridgeException("The Airlink desktop app does not answer. Is it open?");
		}
		if (r.statusCode() < 200 || r.statusCode() >= 300) {
			String message = "Airlink refused the request (HTTP " + r.statusCode() + ").";
			try {
				JsonObject err = JsonParser.parseString(r.body()).getAsJsonObject();
				if (err.has("error") && !err.get("error").isJsonNull()) {
					JsonElement e = err.get("error");
					message = e.isJsonObject() ? string(e.getAsJsonObject(), "message") : e.getAsString();
				}
			} catch (Exception ignored) {
			}
			throw new BridgeException(message);
		}
		if (r.body() == null || r.body().isBlank()) return new JsonObject();
		return JsonParser.parseString(r.body()).getAsJsonObject();
	}

	private static String string(JsonObject o, String key) {
		if (o == null || !o.has(key) || o.get(key).isJsonNull()) return "";
		JsonElement e = o.get(key);
		return e.isJsonPrimitive() ? e.getAsString() : "";
	}

	public static List<Server> servers() throws Exception {
		JsonObject o = request("GET", "/v1/servers", null);
		List<Server> out = new ArrayList<>();
		JsonArray list = o.has("servers") && o.get("servers").isJsonArray() ? o.getAsJsonArray("servers") : new JsonArray();
		for (JsonElement e : list) {
			if (!e.isJsonObject()) continue;
			JsonObject s = e.getAsJsonObject();
			List<String> names = new ArrayList<>();
			if (s.has("playerNames") && s.get("playerNames").isJsonArray()) {
				for (JsonElement n : s.getAsJsonArray("playerNames")) if (n.isJsonPrimitive()) names.add(n.getAsString());
			}
			out.add(new Server(
				string(s, "id"), string(s, "shortId"), string(s, "panel"), string(s, "panelName"), string(s, "name"),
				string(s, "address"), string(s, "status"), string(s, "software"), string(s, "version"),
				s.has("players") && !s.get("players").isJsonNull() ? s.get("players").getAsInt() : 0,
				List.copyOf(names), string(s, "image"),
				!s.has("nodeOnline") || s.get("nodeOnline").getAsBoolean()
			));
		}
		return List.copyOf(out);
	}

	private static String serverPath(String panel, String server, String rest) {
		return "/v1/panels/" + panel + "/servers/" + server + "/" + rest;
	}

	public static List<ConsoleLine> console(String panel, String server, int lines) throws Exception {
		JsonObject o = request("GET", serverPath(panel, server, "console") + "?lines=" + Math.max(1, Math.min(500, lines)), null);
		List<ConsoleLine> out = new ArrayList<>();
		JsonArray list = o.has("lines") && o.get("lines").isJsonArray() ? o.getAsJsonArray("lines") : new JsonArray();
		for (JsonElement e : list) {
			if (e.isJsonObject()) {
				JsonObject l = e.getAsJsonObject();
				long n = l.has("s") && l.get("s").isJsonPrimitive() ? l.get("s").getAsLong() : out.size();
				out.add(new ConsoleLine(n, string(l, "x")));
			} else if (e.isJsonPrimitive()) {
				out.add(new ConsoleLine(out.size(), e.getAsString()));
			}
		}
		return List.copyOf(out);
	}

	public static List<String> players(String panel, String server) throws Exception {
		JsonObject o = request("GET", serverPath(panel, server, "players"), null);
		List<String> out = new ArrayList<>();
		JsonArray list = o.has("players") && o.get("players").isJsonArray() ? o.getAsJsonArray("players") : new JsonArray();
		for (JsonElement e : list) if (e.isJsonPrimitive()) out.add(e.getAsString());
		return List.copyOf(out);
	}

	public static void command(String panel, String server, String command) throws Exception {
		JsonObject body = new JsonObject();
		body.addProperty("command", command);
		request("POST", serverPath(panel, server, "command"), body);
	}

	public static void power(String panel, String server, String action) throws Exception {
		JsonObject body = new JsonObject();
		body.addProperty("action", action);
		request("POST", serverPath(panel, server, "power"), body);
	}

	public static Join takeJoin() throws Exception {
		JsonObject o = request("GET", "/v1/join", null);
		if (!o.has("join") || o.get("join").isJsonNull() || !o.get("join").isJsonObject()) return null;
		JsonObject j = o.getAsJsonObject("join");
		String address = string(j, "address");
		if (address.isEmpty()) return null;
		return new Join(string(j, "panel"), string(j, "server"), string(j, "name"), address);
	}

	public static final class BridgeException extends Exception {
		public BridgeException(String message) {
			super(message);
		}
	}
}
